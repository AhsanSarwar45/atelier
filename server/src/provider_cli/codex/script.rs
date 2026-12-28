//! The scripts of Codex's code mode, and the calls each one makes.
//!
//! In code mode one call runs a short piece of JavaScript, and the script calls
//! the tools. The row says what was done, so the calls are read out of the
//! script without running it. A command the script puts together while it runs
//! is not known and is left out.

use serde_json::json;

use crate::provider_cli::tools::{self, Carried};

/// A script this long is generated; its first calls say enough.
const MOST_CALLS: usize = 64;

/// The calls a script or a patch makes, in order. None for a shell command.
pub fn carries(text: &str) -> Vec<Carried> {
    if text.trim_start().starts_with("*** Begin Patch") {
        return edits(&patched_files(text));
    }
    if !is_script(text) {
        return Vec::new();
    }
    let mut carried = Vec::new();
    let mut patched = false;
    for (tool, given) in calls(text) {
        match tool {
            "exec_command" | "exec" => {
                carried.extend(argument(given, &["cmd", "command"]).map(|command| Carried { name: tools::BASH, input: json!({"command":command}) }));
            }
            "write_stdin" | "wait" => carried.push(Carried { name: tools::WAIT, input: json!({}) }),
            // The patch is often a constant beside the call, so the files are
            // read from the whole script, once.
            "apply_patch" if !patched => {
                patched = true;
                carried.extend(edits(&patched_files(text)));
            }
            "view_image" => {
                let input = argument(given, &["path"]).map_or_else(|| json!({}), |path| json!({"file_path":path}));
                carried.push(Carried { name: tools::READ, input });
            }
            "web__run" if given.contains("search_query") => {
                let input = argument(given, &["q"]).map_or_else(|| json!({}), |query| json!({"query":query}));
                carried.push(Carried { name: tools::WEB_SEARCH, input });
            }
            "web__run" => carried.push(Carried { name: tools::WEB_FETCH, input: json!({}) }),
            _ => {}
        }
    }
    carried
}

/// The files a patch names. In a script its lines are parted by a written
/// `\n`.
pub fn patched_files(patch: &str) -> Vec<String> {
    patch
        .replace("\\n", "\n")
        .lines()
        .filter_map(|line| ["Update", "Add", "Delete"].iter().find_map(|how| line.strip_prefix("*** ")?.strip_prefix(how)?.strip_prefix(" File: ")))
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .collect()
}

pub fn edits(files: &[String]) -> Vec<Carried> {
    files.iter().map(|path| Carried { name: tools::EDIT, input: json!({"file_path":path}) }).collect()
}

/// A script begins as no shell command does.
fn is_script(text: &str) -> bool {
    let text = text.trim_start();
    let begins = |word: &str| text.strip_prefix(word).is_some_and(|rest| !rest.starts_with(in_name));
    text.strip_prefix("//").is_some_and(|rest| rest.trim_start().starts_with("@exec")) || ["const", "let", "var", "await"].into_iter().any(begins)
}

/// Each tool the script calls and what it is given, as written.
fn calls(script: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut code = script;
    while let Some(next) = code.chars().next().filter(|_| found.len() < MOST_CALLS) {
        if let Some(rest) = past_words(code) {
            code = rest;
        } else if in_name(next) {
            let (name, rest) = code.split_at(code.find(|at| !in_name(at)).unwrap_or(code.len()));
            code = rest;
            let tool = name.strip_prefix("tools.").or_else(|| name.strip_prefix("functions.")).or_else(|| (name == "exec_command").then_some(name));
            if let (Some(tool), Some(open)) = (tool, rest.trim_start().strip_prefix('(')) {
                let end = closing(open);
                found.push((tool, &open[..end]));
                code = open.get(end + 1..).unwrap_or_default();
            }
        } else {
            code = &code[next.len_utf8()..];
        }
    }
    found
}

/// Where the bracket that is already open closes. The end of the text when it
/// does not: an older row keeps only the start of a long script.
fn closing(code: &str) -> usize {
    let mut rest = code;
    let mut open = 1;
    while let Some(next) = rest.chars().next() {
        if let Some(after) = past_words(rest) {
            rest = after;
            continue;
        }
        open += i32::from(next == '(') - i32::from(next == ')');
        if open == 0 {
            return code.len() - rest.len();
        }
        rest = &rest[next.len_utf8()..];
    }
    code.len()
}

/// The first of these arguments that is given as plain text.
fn argument(given: &str, names: &[&str]) -> Option<String> {
    let mut code = given;
    while let Some(next) = code.chars().next() {
        let (name, rest) = if let Some((said, rest)) = literal(code) {
            (said, rest)
        } else if in_name(next) {
            let (name, rest) = code.split_at(code.find(|at| !in_name(at)).unwrap_or(code.len()));
            (name.to_string(), rest)
        } else {
            code = &code[next.len_utf8()..];
            continue;
        };
        code = rest;
        if let Some(value) = rest.trim_start().strip_prefix(':').filter(|_| names.contains(&name.as_str())) {
            if let Some((said, _)) = literal(value.trim_start()) {
                return Some(said);
            }
        }
    }
    None
}

/// The code after the string or the comment it begins with.
fn past_words(code: &str) -> Option<&str> {
    if let Some((_, rest)) = literal(code) {
        return Some(rest);
    }
    let after = |comment: &'_ str, end: &str| comment.find(end).map_or(code.len(), |at| code.len() - comment.len() + at + end.len());
    code.strip_prefix("//").map(|comment| after(comment, "\n")).or_else(|| code.strip_prefix("/*").map(|comment| after(comment, "*/"))).map(|at| &code[at..])
}

/// The string the code begins with, and the code after it. A string that was
/// cut off is worth as much as there is of it.
fn literal(code: &str) -> Option<(String, &str)> {
    let mut rest = code.chars();
    let quote = rest.next().filter(|quote| matches!(quote, '"' | '\'' | '`'))?;
    let mut said = String::new();
    while let Some(next) = rest.next().filter(|next| *next != quote) {
        if next != '\\' {
            said.push(next);
            continue;
        }
        said.extend(rest.next().map(|escaped| match escaped {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            other => other,
        }));
    }
    Some((said, rest.as_str()))
}

fn in_name(at: char) -> bool {
    at.is_alphanumeric() || matches!(at, '_' | '$' | '.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(script: &str) -> Vec<(&'static str, String)> {
        let said = |input: serde_json::Value| input.as_object().and_then(|fields| fields.values().next()?.as_str().map(str::to_string));
        carries(script).into_iter().map(|call| (call.name, said(call.input).unwrap_or_default())).collect()
    }

    #[test]
    fn a_script_carries_the_calls_it_makes_in_order() {
        for (script, calls) in [
            (r#"const r = await tools.exec_command({"cmd":"git status --short"}); text(r.output)"#, vec![("Bash", "git status --short")]),
            (
                r#"const a = await tools.exec_command({"cmd":"npm test"}); const b = await tools.exec_command({"cmd":"git status --short"})"#,
                vec![("Bash", "npm test"), ("Bash", "git status --short")],
            ),
            (
                "const [a, b] = await Promise.all([tools.exec_command({ cmd: 'npm test' }), functions.exec_command({ command: `cargo test` })]);",
                vec![("Bash", "npm test"), ("Bash", "cargo test")],
            ),
            (r#"const r = await tools.write_stdin({"session_id":12,"chars":""}); text(r.output)"#, vec![("Wait", "")]),
            (
                r#"const patch = "*** Begin Patch\n*** Update File: /repo/src/a.ts\n*** End Patch"; await tools.apply_patch(patch)"#,
                vec![("Edit", "/repo/src/a.ts")],
            ),
            (r#"const r = await tools.view_image({"path":"/tmp/screen.png"})"#, vec![("Read", "/tmp/screen.png")]),
            (r#"const r = await tools.web__run({"search_query":[{"q":"Codex docs"}]})"#, vec![("WebSearch", "Codex docs")]),
            (r#"// @exec
await tools.exec_command({cmd: "printf \"%s\" \"rm -rf /\""})"#, vec![("Bash", r#"printf "%s" "rm -rf /""#)]),
        ] {
            assert_eq!(read(script), calls.into_iter().map(|(name, said)| (name, said.to_string())).collect::<Vec<_>>(), "{script}");
        }
    }

    #[test]
    fn code_that_only_mentions_a_call_makes_none() {
        let script = "const example = \"tools.exec_command({cmd: 'npm test'})\";\n// tools.exec_command({cmd: 'one'})\n/* tools.exec_command({cmd: 'two'}) */\nconst result = await tools.exec_command({cmd: 'rm -rf cache'});\ntext(result.output);";
        assert_eq!(read(script), [("Bash", "rm -rf cache".to_string())]);
        assert!(read("const r = await tools.exec_command({ cmd: makeCommand() })").is_empty());
        assert!(read("const r = mytools.exec_command({ cmd: 'pwd' })").is_empty());
        assert!(read("grep -rn 'tools.exec_command({cmd: 1})' src").is_empty());
    }

    #[test]
    fn a_script_cut_off_in_a_command_carries_what_is_left_of_it() {
        assert_eq!(read(r#"const r = await tools.exec_command({"cmd":"git status --sho"#), [("Bash", "git status --sho".to_string())]);
    }
}
