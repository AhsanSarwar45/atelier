//! Runs whose program and Atelier answer each other, with a shell script for
//! the program. Runs that read their whole input first are in
//! `tests/it/ai_runs.rs`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;

use super::{process, Account, Failure, FailureKind, Heard, Listening, OneShot, Run};
use crate::provider_cli::one_shot::{Asked, Input, ModelSize, Next, Supports};

/// It keeps a conversation of every run, and notes which were removed and
/// whether the program had ended by then.
#[derive(Default)]
struct Keeps {
    program: AtomicU32,
    forgotten: Mutex<Vec<(String, bool)>>,
}

impl OneShot for Keeps {
    fn supports(&self) -> Supports {
        Supports::default()
    }

    fn model(&self, _: ModelSize) -> Option<&'static str> {
        None
    }

    fn without_effort(&self) -> &'static [&'static str] {
        &[]
    }

    fn prepare(&self, _: &mut Run, _: &Asked) -> std::io::Result<Input> {
        unreachable!("the tests make the input themselves")
    }

    fn read(&self, _: &str, _: &mut Heard) {
        unreachable!("an exchange reads its own lines")
    }

    fn forget(&self, _: Account, conversation: String) -> BoxFuture<'static, ()> {
        let ended = !alive(self.program.load(Ordering::Relaxed));
        self.forgotten.lock().unwrap().push((conversation, ended));
        Box::pin(async {})
    }
}

fn alive(program: u32) -> bool {
    // A program that was ended and not waited for is a zombie, state `Z`.
    std::fs::read_to_string(format!("/proc/{program}/stat")).is_ok_and(|stat| !stat.rsplit(')').next().unwrap_or("").trim().starts_with('Z'))
}

/// Greets, asks what the program is ready for, and takes its answer.
fn exchange(once: &'static Keeps) -> Input {
    let read = move |line: &str, heard: &mut Heard| match line.split_once(' ') {
        Some(("ready", program)) => {
            once.program.store(program.parse().unwrap(), Ordering::Relaxed);
            heard.conversation = Some("kept".into());
            Next::Say(b"question\n".to_vec())
        }
        Some(("answer", text)) => {
            heard.text = text.to_string();
            Next::Over
        }
        _ => Next::Listen,
    };
    Input::Exchange { first: b"hello\n".to_vec(), read: Box::new(read) }
}

/// What came of `script`, what was heard, and what was then removed.
async fn run(script: &str, limit: Duration) -> (Result<process::Status, Failure>, String, Vec<(String, bool)>) {
    let once: &'static Keeps = Box::leak(Box::default());
    let mut command = tokio::process::Command::new("sh");
    command.args(["-c", script]);
    let (mut listening, gone) = Listening::new(once, Account::System);
    let ended = process::talk(command, exchange(once), once, limit, &mut listening.heard, gone).await;
    let text = listening.heard.text.clone();
    drop(listening);
    (ended, text, removed(once).await)
}

/// What was removed, waited for up to five seconds.
async fn removed(once: &Keeps) -> Vec<(String, bool)> {
    for _ in 0..500 {
        if !once.forgotten.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    once.forgotten.lock().unwrap().clone()
}

const ASKED: &str = "read first; echo noise; echo ready $$; read second;";

#[tokio::test]
async fn each_line_is_answered_and_the_conversation_removed() {
    let script = format!("{ASKED} echo \"answer $first $second\"; cat; echo answer too late");
    let (ended, text, forgotten) = run(&script, Duration::from_secs(20)).await;
    assert!(ended.is_ok_and(|status| status.success));
    assert_eq!(text, "hello question", "a line after the answer is not read");
    assert_eq!(forgotten, [("kept".to_string(), true)]);
}

#[tokio::test]
async fn an_answer_counts_however_the_program_ends() {
    let started = Instant::now();
    for end in ["exit 3", "exec sleep 60"] {
        let (ended, text, forgotten) = run(&format!("{ASKED} echo answer yes; {end}"), Duration::from_secs(20)).await;
        assert!(ended.is_ok_and(|status| status.success), "{end}");
        assert_eq!(text, "yes", "{end}");
        assert_eq!(forgotten, [("kept".to_string(), true)], "{end}");
    }
    assert!(started.elapsed() < Duration::from_secs(10), "it waited for a program that had answered");
}

#[tokio::test]
async fn a_program_that_ends_without_an_answer_failed() {
    let (ended, _, forgotten) = run(&format!("{ASKED} echo broken >&2; exit 3"), Duration::from_secs(20)).await;
    let status = ended.unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!((status.success, status.errors.as_str()), (false, "broken"));
    assert_eq!(forgotten, [("kept".to_string(), true)]);
}

#[tokio::test]
async fn a_run_out_of_time_or_cancelled_leaves_no_conversation() {
    let hangs = format!("{ASKED} exec sleep 60");
    let (ended, _, forgotten) = run(&hangs, Duration::from_millis(600)).await;
    assert_eq!(ended.err().map(|failure| failure.kind), Some(FailureKind::TimedOut));
    assert_eq!(forgotten, [("kept".to_string(), true)]);

    let once: &'static Keeps = Box::leak(Box::default());
    let running = tokio::spawn(async move {
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", &hangs]);
        let (mut listening, gone) = Listening::new(once, Account::System);
        process::talk(command, exchange(once), once, Duration::from_secs(20), &mut listening.heard, gone).await.map(drop)
    });
    while once.program.load(Ordering::Relaxed) == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.abort();
    assert!(running.await.is_err_and(|error| error.is_cancelled()));
    assert_eq!(removed(once).await, [("kept".to_string(), true)]);
}
