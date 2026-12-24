//! The origin of a sign-up: the name of the link of the public site that brought the person.

/// The name of a link of the public site: 1 to 64 lower case letters, digits or dashes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignUpSource(String);

impl SignUpSource {
    /// The maximum number of characters.
    pub const MAX_LEN: usize = 64;

    /// Returns the origin of a name, or `None` if the name does not have the form. A bad name is
    /// not an error: it never stops a sign-up.
    pub fn from_name(name: &str) -> Option<Self> {
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let valid = (1..=Self::MAX_LEN).contains(&name.len()) && name.chars().all(allowed);
        valid.then(|| Self(name.to_owned()))
    }

    /// Returns the origin as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the form of an origin.

    use super::SignUpSource;

    /// A name of 1 to 64 lower case letters, digits and dashes stays as it is.
    #[test]
    fn from_name_keeps_a_good_name() {
        let longest = "a".repeat(SignUpSource::MAX_LEN);
        for name in ["a", "7", "-", "home-hero", longest.as_str()] {
            let source = SignUpSource::from_name(name);
            assert_eq!(source.as_ref().map(SignUpSource::as_str), Some(name));
        }
    }

    /// Another name gives nothing, with no trim and no change of case.
    #[test]
    fn from_name_ignores_a_bad_name() {
        let too_long = "a".repeat(SignUpSource::MAX_LEN + 1);
        let names = [
            "",
            too_long.as_str(),
            "Home-hero",
            "home hero",
            " home-hero",
            "h\u{e9}ro",
            "home_hero",
            "<script>x",
            "home-hero\n",
        ];
        for name in names {
            assert_eq!(SignUpSource::from_name(name), None, "{name:?}");
        }
    }
}
