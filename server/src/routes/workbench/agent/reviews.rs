//! Independent, read-only reviews. Only the runner assigns infrastructure failures.
use super::*;
use crate::provider_cli;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncWriteExt;

async fn git(dir: &Path, args: &[&str]) -> Result<String, Value> {
    let result = crate::launch::git("git", dir)
        .map_err(failure)?
        .args(args)
        .output()
        .await
        .map_err(failure)?;
    if !result.status.success() {
        return Err(err(
            "invalid_revision",
            String::from_utf8_lossy(&result.stderr),
        ));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_string())
}
fn result(job: Value) -> Answer {
    let code = match job["verdict"].as_str() {
        Some("PASS") => return Ok(job),
        Some("TIMEOUT") => "timeout",
        Some("NEEDS_WORK") => "needs_work",
        _ => "reviewer_error",
    };
    let mut out = job;
    out["code"] = json!(code);
    Err(out)
}
async fn execute(mut cmd: tokio::process::Command, packet: String) -> Answer {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(failure)?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| failure("Reviewer stdin unavailable"))?;
    let write = tokio::spawn(async move { input.write_all(packet.as_bytes()).await });
    let output = child.wait_with_output().await.map_err(failure)?;
    let _ = write.await;
    let raw: Value =
        serde_json::from_slice(&output.stdout).map_err(|_| failure("Invalid reviewer response"))?;
    if !output.status.success() || raw["is_error"] == true {
        return Err(failure("Reviewer failed"));
    }
    let verdict = raw
        .get("structured_output")
        .cloned()
        .or_else(|| serde_json::from_str(raw["result"].as_str()?).ok())
        .unwrap_or_else(|| raw.clone());
    let findings = verdict["findings"]
        .as_array()
        .ok_or_else(|| failure("Missing findings"))?;
    if !verdict["summary"].is_string()
        || !matches!(
            (verdict["verdict"].as_str(), findings.is_empty()),
            (Some("PASS"), true) | (Some("NEEDS_WORK"), false)
        )
    {
        return Err(failure("Inconsistent reviewer verdict"));
    }
    Ok(
        json!({"raw":raw,"findings":findings,"verdict":verdict["verdict"],"summary":verdict["summary"]}),
    )
}
pub(super) async fn run(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    if matches!(r.path.as_str(), "review status" | "review result") {
        let id = r.required(0)?;
        let until = tokio::time::Instant::now()
            + Duration::from_secs(
                r.flag("--wait")
                    .and_then(|x| x.parse::<u64>().ok())
                    .unwrap_or(0)
                    .min(3600),
            );
        loop {
            let job = read(state, &format!("review.{}.{id}", c.project_id));
            if job.is_null() {
                return Err(err("not_found", id));
            }
            if r.path == "review status" {
                return Ok(job);
            }
            if job["state"] != "running" {
                return result(job);
            }
            if tokio::time::Instant::now() >= until {
                return Err(err("pending", id));
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    let mut request = r.clone();
    request
        .args
        .extend(["--for".into(), "external-review".into()]);
    for key in ["provider", "account", "reviewer"] {
        if let Some(value) = read(state, &format!("setting.global.review.{key}")).as_str() {
            request.args.extend([format!("--{key}"), value.into()])
        }
    }
    request.cwd = c.cwd.clone();
    let mut choice = accounts::recommend(state, &request).await?;
    let alternatives = choice["alternatives"].take();
    if r.path == "review available" {
        let mut all = vec![choice];
        all.extend(alternatives.as_array().into_iter().flatten().cloned());
        return Ok(Value::Array(all));
    }
    if r.path == "review recommend" {
        return Ok(choice);
    }
    let p = choice["provider"].as_str().unwrap_or_default();
    let provider = provider_cli::called(p).ok_or_else(|| err("unknown_provider", p))?;
    let account = state
        .registry()
        .account(p, choice["account"].as_str())
        .map_err(failure)?;
    let reviewer = choice["reviewer"].as_str().unwrap_or("reviewer");
    let args = provider
        .review_args(reviewer)
        .ok_or_else(|| err("no_compatible_account", "Provider has no reviewer support"))?;
    let dir = Path::new(&c.cwd);
    let mut refs = vec![];
    for key in ["--base", "--head"] {
        let rev = r.flag(key).ok_or_else(|| err("invalid_revision", key))?;
        refs.push(
            git(
                dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{rev}^{{commit}}"),
                ],
            )
            .await?,
        )
    }
    let diff = git(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            &refs[0],
            &refs[1],
            "--",
        ],
    )
    .await?;
    let packet=format!("Review these changes independently. Do not change files. Return a structured verdict with evidence for every finding.\nBase {}\nHead {}\nCriteria {}\nEvidence {}\n{}",refs[0],refs[1],r.flag("--criteria").unwrap_or("Correctness and regressions"),r.flag("--evidence").unwrap_or_default(),diff);
    let mut run = provider_cli::Run::new(provider).map_err(failure)?;
    run.args(args);
    let mut cmd = run
        .on(&account)
        .await
        .map_err(failure)?
        .command(crate::launch::Purpose::Agent);
    cmd.current_dir(dir);
    let id = uuid::Uuid::new_v4().to_string();
    let key = format!("review.{}.{id}", c.project_id);
    let job = json!({"id":id,"chatId":id,"project":c.project_id,"reviewer":reviewer,"base":refs[0],"head":refs[1],
        "account":choice["account"],"provider":p,"attempts":1,"state":"running","readOnly":true});
    write(state, &key, &job)?;
    let mut finished = job.clone();
    let db = state.clone();
    let timeout = Duration::from_secs(
        r.flag("--timeout")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(300)
            .min(3600),
    );
    tokio::spawn(async move {
        let outcome = match tokio::time::timeout(timeout, execute(cmd, packet)).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(e)) => json!({"verdict":"REVIEWER_ERROR","error":e}),
            Err(_) => json!({"verdict":"TIMEOUT"}),
        };
        for (k, v) in outcome.as_object().into_iter().flatten() {
            finished[k] = v.clone()
        }
        finished["state"] = json!("finished");
        let _ = write(&db, &key, &finished);
        let _ = event(
            &db,
            "review.completed",
            &id,
            json!({"verdict":finished["verdict"]}),
        );
    });
    Ok(job)
}
