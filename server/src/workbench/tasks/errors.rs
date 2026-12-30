//! The errors in one payload. Validators add every error they find, so one
//! refusal lists all of them (docs/tasks.md, "Errors in a payload").

#[derive(Default)]
pub struct Errors(Vec<String>);

impl Errors {
    pub fn add(&mut self, error: impl Into<String>) {
        self.0.push(error.into());
    }

    /// The value, or None with its error added.
    pub fn check<T>(&mut self, result: Result<T, String>) -> Option<T> {
        result.map_err(|error| self.add(error)).ok()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn into_list(self) -> Vec<String> {
        self.0
    }

    /// The validated value, or the refusal when any error was added.
    pub fn finish<T>(self, value: Option<T>) -> Result<T, String> {
        match value {
            Some(value) if self.is_empty() => Ok(value),
            _ => Err(self.message()),
        }
    }

    /// One error as it is; several as a list, one `- ` line for each.
    fn message(&self) -> String {
        if let [error] = self.0.as_slice() {
            return error.clone();
        }
        let lines: Vec<String> = self.0.iter().map(|error| format!("\n- {}", error.replace('\n', "\n  "))).collect();
        format!("The payload has {} errors:{}", self.0.len(), lines.concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_returned_only_without_errors() {
        assert_eq!(Errors::default().finish(Some(1)), Ok(1));
        let mut errors = Errors::default();
        assert_eq!(errors.check(Ok(2)), Some(2));
        assert_eq!(errors.check::<i32>(Err("a is required".into())), None);
        assert_eq!(errors.finish(Some(1)), Err("a is required".to_string()));
    }

    /// A regex error spans lines; only an error's first line starts a list entry.
    #[test]
    fn an_error_of_several_lines_stays_one_list_entry() {
        let mut errors = Errors::default();
        errors.add("red is not a valid regex:\n- (");
        errors.add("a is required");
        assert_eq!(errors.finish(Some(())), Err("The payload has 2 errors:\n- red is not a valid regex:\n  - (\n- a is required".to_string()));
    }
}
