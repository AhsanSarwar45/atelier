//! The data in Bilibili's search page.
//!
//! The page has it as a call of a function whose arguments hold the values
//! that repeat: `window.__pinia=(function(a,b){return {…is_pay:a…}}(0,"x"))`.
//! It is read as data here. Nothing of it ever runs, and a form this reader
//! does not know is an error.

use std::collections::HashMap;

use serde_json::{Map, Number, Value};

const BEGIN: &str = "window.__pinia=(function(";
const DEEPEST: usize = 40;

/// The state of the page, or `None` when it has another form.
pub fn state(page: &str) -> Option<Value> {
    let rest = &page[page.find(BEGIN)? + BEGIN.len()..];
    let rest = &rest[..rest.find("</script>")?];
    let (names, rest) = rest.split_once("){return ")?;
    let (body, arguments) = rest.rsplit_once("}(")?;
    let mut reader = Reader { text: arguments.as_bytes(), at: 0, names: HashMap::new() };
    let mut values = Vec::new();
    loop {
        reader.space();
        if reader.peek()? == b')' {
            break;
        }
        values.push(reader.value(0)?);
        reader.space();
        if !reader.take(b',') && reader.peek()? != b')' {
            return None;
        }
    }
    let names = names.split(',').map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).zip(values).collect();
    let mut reader = Reader { text: body.as_bytes(), at: 0, names };
    let state = reader.value(0)?;
    reader.space();
    reader.take(b';');
    reader.space();
    (reader.at == reader.text.len()).then_some(state)
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    names: HashMap<String, Value>,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn space(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        let here = self.peek() == Some(byte);
        self.at += usize::from(here);
        here
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        self.space();
        if depth > DEEPEST {
            return None;
        }
        match self.peek()? {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => self.string().map(Value::String),
            _ => self.word(),
        }
    }

    fn object(&mut self, depth: usize) -> Option<Value> {
        let mut made = Map::new();
        self.at += 1;
        loop {
            self.space();
            if self.take(b'}') {
                return Some(Value::Object(made));
            }
            let name = if self.peek()? == b'"' { self.string()? } else { self.name()?.to_string() };
            self.space();
            if !self.take(b':') {
                return None;
            }
            made.insert(name, self.value(depth + 1)?);
            self.space();
            if !self.take(b',') && self.peek()? != b'}' {
                return None;
            }
        }
    }

    fn array(&mut self, depth: usize) -> Option<Value> {
        let mut made = Vec::new();
        self.at += 1;
        loop {
            self.space();
            if self.take(b']') {
                return Some(Value::Array(made));
            }
            made.push(self.value(depth + 1)?);
            self.space();
            if !self.take(b',') && self.peek()? != b']' {
                return None;
            }
        }
    }

    /// A string has JSON's form, so JSON's own reader reads it.
    fn string(&mut self) -> Option<String> {
        let begin = self.at;
        self.at += 1;
        loop {
            match self.peek()? {
                b'\\' => self.at += 2,
                b'"' => break,
                _ => self.at += 1,
            }
        }
        self.at += 1;
        serde_json::from_slice(self.text.get(begin..self.at)?).ok()
    }

    /// Letters, digits, `_`, `$`, and what a number may have besides.
    fn name(&mut self) -> Option<&str> {
        let begin = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_alphanumeric() || b"_$.-+".contains(&byte)) {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[begin..self.at]).ok().filter(|name| !name.is_empty())
    }

    fn word(&mut self) -> Option<Value> {
        let word = self.name()?.to_string();
        match word.as_str() {
            "true" => return Some(Value::Bool(true)),
            "false" => return Some(Value::Bool(false)),
            "null" => return Some(Value::Null),
            // `void 0`, the short form of `undefined`.
            "void" => {
                self.space();
                return self.name().filter(|zero| *zero == "0").map(|_| Value::Null);
            }
            _ => {}
        }
        if let Some(value) = self.names.get(&word) {
            return Some(value.clone());
        }
        if !word.starts_with(|first: char| first.is_ascii_digit() || first == '.' || first == '-') {
            return None;
        }
        word.parse::<i64>().map(Value::from).ok().or_else(|| Number::from_f64(word.parse().ok()?).map(Value::Number))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(body: &str, arguments: &str) -> String {
        format!("<script>window.__pinia=(function(a,b,c){{return {body}}}({arguments}))</script>")
    }

    #[test]
    fn repeated_values_are_put_in_their_places() {
        let read = state(&page(r#"{list:[{"id":1,pay:b,"title":"a \"b\" \u003cem>}("}],next:a,rate:.5,none:void 0,less:-2}"#, r#"null,0,"x""#));
        assert_eq!(read, Some(json!({"list": [{"id": 1, "pay": 0, "title": "a \"b\" <em>}("}], "next": null, "rate": 0.5, "none": null, "less": -2})));
    }

    #[test]
    fn anything_but_data_is_an_error() {
        for body in ["{a:fetch('x')}", "{a:b()}", "{a:`x`}", "{a:unknown}", "{a:1", "{a:function(){}}", "{a:1}+{}"] {
            assert_eq!(state(&page(body, "1,2,3")), None, "{body}");
        }
        assert_eq!(state("<script>window.__pinia=somethingNew()</script>"), None);
        assert_eq!(state(&page(&"[".repeat(5000), "1")), None);
    }
}
