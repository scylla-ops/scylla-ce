//! The rules of the server for the program, its version and the suggested labels, checked before
//! the runner connects.

/// The most characters of a program name or of a version.
const MAX_TEXT: usize = 100;

/// The most characters of a label.
const MAX_LABEL: usize = 32;

/// The most suggested labels.
const MAX_LABELS: usize = 16;

/// Trims a program name or a version, and checks it: not empty, at most 100 characters, and no
/// control character.
pub(super) fn text(what: &str, raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!("the {what} has more than {MAX_TEXT} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("the {what} has a control character"));
    }
    Ok(text.to_owned())
}

/// Trims the suggested labels, and checks them: at most 16, each one time, each a label.
pub(super) fn labels(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.len() > MAX_LABELS {
        return Err(format!("the runner suggests more than {MAX_LABELS} labels"));
    }
    let mut labels: Vec<String> = Vec::new();
    for raw in raw {
        let label = label(raw)?;
        if labels.contains(&label) {
            return Err(format!("the label {label} is suggested two times"));
        }
        labels.push(label);
    }
    Ok(labels)
}

/// Trims a label and checks it: 1 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`, with a
/// letter or a digit first.
fn label(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    let allowed =
        |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_');
    let first = text
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if first && text.len() <= MAX_LABEL && text.chars().all(allowed) {
        Ok(text.to_owned())
    } else {
        Err(format!("the label {raw:?} is not a label: use 1 to {MAX_LABEL} characters of a-z, 0-9, '.', '_' and '-', with a letter or a digit first"))
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the rules.

    use super::{labels, text};

    /// A text is trimmed, and a long text, an empty text or a control character is refused.
    #[test]
    fn text_trims_and_refuses_bad_texts() {
        // given
        let texts = [" acme ", "", "a\nb", &"a".repeat(101), &"é".repeat(100)];

        // when
        let checked: Vec<_> = texts.iter().map(|raw| text("program", raw).ok()).collect();

        // then
        let long = "é".repeat(100);
        assert_eq!(
            checked,
            vec![Some("acme".to_owned()), None, None, None, Some(long)]
        );
    }

    /// Labels are trimmed, and a duplicate or a 17th label is refused.
    #[test]
    fn labels_refuse_duplicates_and_too_many() {
        // given
        let duplicate = vec!["gpu".to_owned(), " gpu ".to_owned()];
        let many: Vec<String> = (0..17).map(|n| format!("l{n}")).collect();

        // when
        let trimmed = labels(&[" gpu ".to_owned(), "x86_64".to_owned()]);

        // then
        assert_eq!(trimmed, Ok(vec!["gpu".to_owned(), "x86_64".to_owned()]));
        assert!(labels(&duplicate).is_err());
        assert!(labels(&many).is_err());
        assert!(labels(&["-gpu".to_owned()]).is_err());
        assert!(labels(&["GPU".to_owned()]).is_err());
    }
}
