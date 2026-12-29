//! What a pin says when it is folded to one line.

use serde_json::json;

use super::asked;

/// A folded question pin is all the user sees of it, so it says the question
/// the agent asked, not the short header the agent tagged it with.
#[test]
fn a_question_pin_says_the_question() {
    let ask = json!({"kind": "question", "answers": null,
        "questions": [{"id": "db", "header": "Database", "prompt": "Which database?"}]});
    let (kind, title, says) = asked(&ask).expect("an unanswered question is asked");
    assert_eq!((kind, title.as_str(), says.as_str()), ("question", "Database", "Which database?"));
}

/// A question with no words of its own still says what it is.
#[test]
fn a_question_without_a_prompt_says_its_header() {
    let ask = json!({"kind": "question", "answers": null, "questions": [{"id": "db", "header": "Database", "prompt": "  "}]});
    assert_eq!(asked(&ask).map(|(_, _, says)| says).as_deref(), Some("Question: Database"));
}
