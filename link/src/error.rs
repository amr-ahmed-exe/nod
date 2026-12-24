use std::fmt;

#[derive(Debug, Clone)]
pub struct LinkError {
    message: String,
    refused: bool,
}

impl LinkError {
    pub(crate) fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            refused: false,
        }
    }

    pub(crate) fn new(what: &str, cause: impl fmt::Display) -> Self {
        Self::plain(format!("{what}: {cause}"))
    }

    pub(crate) fn refused(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            refused: true,
        }
    }

    pub fn is_refused(&self) -> bool {
        self.refused
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LinkError {}
