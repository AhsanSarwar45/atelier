//! `@merge` when the target branch's checkout has uncommitted changes. The
//! user is asked for permission with the same Allow merge a finished task has
//! (done_needs_merge.rs), whether or not the chat has a task. Run the way the
//! user meets it: the real app, a message sent to a chat in a worktree, and an
//! agent that writes down what it is told.
use super::provider_model_lists::{app, eventually, App};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(cwd)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "commit.gpgsign=false"])
        .args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Merging {
    app: App,
    chat: String,
    /// The project's folder, on `main`.
    repo: PathBuf,
    /// The chat's worktree, on `work`, one commit ahead of `main`.
    work: PathBuf,
}

/// A chat without a task, in a worktree whose branch can be merged.
async fn merging() -> Merging {
    let app = app().await;
    let repo = PathBuf::from(app.project["path"].as_str().unwrap());
    let work = repo.with_file_name("work");
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["worktree", "add", "-q", "-b", "work", work.to_str().unwrap()]);
    std::fs::write(work.join("work.txt"), "done\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "work"]);
    let made = app.command(json!({
        "type": "session.start", "provider": "claude", "projectId": app.project["id"],
        "projectPath": repo, "cwd": work, "permissionMode": "default",
    })).await;
    let chat = made["id"].as_str().or(made["sessionId"].as_str()).unwrap_or_else(|| panic!("no chat id in {made}")).to_string();
    Merging { app, chat, repo, work }
}

impl Merging {
    /// Everything the agent has been sent, oldest first.
    fn told(&self) -> Vec<String> {
        self.app.agents().iter().filter(|entry| entry["event"] == "prompt")
            .map(|entry| entry["text"].as_str().unwrap().to_string()).collect()
    }

    /// The user sends `@merge`; what the agent is sent for it.
    async fn mention(&self) -> String {
        let before = self.told().len();
        self.app.command(json!({"type": "prompt.send", "sessionId": self.chat, "text": "@merge"})).await;
        eventually("the message reach the agent", async || self.told().len() > before).await;
        self.told()[before].clone()
    }

    async fn waiting(&self) -> Vec<Value> {
        reqwest::get(self.app.url("/api/workbench/waiting")).await.unwrap().json().await.unwrap()
    }

    /// The one request on the waiting list.
    async fn request(&self) -> Value {
        let items = self.waiting().await;
        assert_eq!(items.len(), 1, "Allow merge was not offered: the waiting list is {items:?}");
        items[0].clone()
    }

    async fn answer(&self, request: &Value, allow: bool) -> reqwest::StatusCode {
        reqwest::Client::new().post(self.app.url("/api/workbench/command"))
            .json(&json!({"type": "merge.answer", "sessionId": self.chat, "requestId": request["merge"]["id"], "allow": allow}))
            .send().await.unwrap().status()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn uncommitted_changes_ask_the_user_to_allow_the_merge() {
    let f = merging().await;
    std::fs::write(f.repo.join("README.md"), "unrelated draft\n").unwrap();
    let told = f.mention().await;

    let item = f.request().await;
    assert_eq!(item["kind"], "merge");
    assert_eq!(item["sessionId"], f.chat.as_str());
    assert!(item["task"].is_null(), "the chat has no task: {item}");
    assert_eq!(item["merge"]["branch"], "main");
    assert_eq!(item["says"], "Merge into main needs permission");
    crate::pins_by_importance::declares(&item, "blocking");

    assert!(told.contains("Allow merge"), "the agent is not told that the user is being asked: {told}");
    assert!(!told.contains("--ff-only"), "the agent has the merge steps before the user allowed it: {told}");

    // Sent again, it is still one request.
    f.mention().await;
    f.request().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn allowing_it_sends_the_chat_the_steps_that_keep_the_changes() {
    let f = merging().await;
    let draft = f.repo.join("README.md");
    std::fs::write(&draft, "unrelated draft\n").unwrap();
    f.mention().await;
    let request = f.request().await;
    let before = f.told().len();

    assert!(f.answer(&request, true).await.is_success(), "Allow merge was refused");
    eventually("the merge steps reach the agent", async || f.told().len() > before).await;
    let steps = f.told()[before].clone();
    assert!(steps.contains("git merge main") && steps.contains("merge --ff-only work"), "{steps}");
    assert!(steps.contains("Preserve all staged, unstaged and untracked changes"), "{steps}");
    assert!(!steps.contains("Do not merge."), "{steps}");

    assert_eq!(f.waiting().await, Vec::<Value>::new(), "an answered request still waits");
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "unrelated draft\n");
    assert!(!f.repo.join("work.txt").exists(), "allowing it must not run Git itself");
    assert!(!f.answer(&request, true).await.is_success(), "one permission was used twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn denying_it_ends_the_request_without_the_steps() {
    let f = merging().await;
    std::fs::write(f.repo.join("notes.txt"), "untracked draft\n").unwrap();
    f.mention().await;
    let request = f.request().await;
    assert!(f.answer(&request, false).await.is_success(), "Deny was refused");
    assert_eq!(f.waiting().await, Vec::<Value>::new());
    assert!(!f.told().iter().any(|text| text.contains("--ff-only")), "a denied merge gave the agent the steps");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_does_not_allow_the_merge_of_another_branch() {
    let f = merging().await;
    std::fs::write(f.repo.join("README.md"), "unrelated draft\n").unwrap();
    f.mention().await;
    let request = f.request().await;
    git(&f.work, &["checkout", "-q", "-b", "other"]);
    assert!(f.answer(&request, true).await.is_client_error(), "permission moved to another branch");
    assert_eq!(f.waiting().await, Vec::<Value>::new(), "a request that no longer holds still waits");
    assert!(!f.told().iter().any(|text| text.contains("--ff-only")));
}

/// Unchanged by the fix: nothing to ask when nothing is at risk.
#[tokio::test(flavor = "multi_thread")]
async fn a_clean_checkout_is_merged_without_asking() {
    let f = merging().await;
    let told = f.mention().await;
    assert!(told.contains("merge --ff-only work"), "{told}");
    assert_eq!(f.waiting().await, Vec::<Value>::new());
}

/// A notice Atelier sends can quote `@merge`, such as in a proposal's title.
/// Nobody asked for a merge then.
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_quotes_it_asks_for_nothing() {
    let f = merging().await;
    std::fs::write(f.repo.join("README.md"), "unrelated draft\n").unwrap();
    f.app.command(json!({
        "type": "prompt.send", "sessionId": f.chat, "from": {"kind": "proposal", "label": "You answered a proposal"},
        "text": "Owner chose Work without a task for proposal \"Offer a button when @merge finds changes\": do the work without a task.",
    })).await;
    eventually("the notice reach the agent", async || !f.told().is_empty()).await;
    let told = f.told()[0].clone();
    assert!(!told.contains("The user asks you to merge"), "a quoted @merge was read as a request: {told}");
    assert_eq!(f.waiting().await, Vec::<Value>::new());
}
