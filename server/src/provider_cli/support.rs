//! An adapter's answer to "can you do this?".

/// `No` carries a finished sentence for the user.
pub enum Support<T: ?Sized + 'static> {
    Yes(&'static T),
    No(&'static str),
}

impl<T: ?Sized> Support<T> {
    pub fn yes(self) -> Option<&'static T> {
        match self {
            Self::Yes(capability) => Some(capability),
            Self::No(_) => None,
        }
    }

    /// For routes and commands: the sentence is the error the user reads.
    pub fn or_refuse(self) -> Result<&'static T, String> {
        match self {
            Self::Yes(capability) => Ok(capability),
            Self::No(why) => Err(why.into()),
        }
    }

    /// The answer to a question about a part of this capability. Without the
    /// capability there is no part, for the same reason.
    pub fn and<U: ?Sized>(self, part: impl FnOnce(&'static T) -> Support<U>) -> Support<U> {
        match self {
            Self::Yes(capability) => part(capability),
            Self::No(why) => Support::No(why),
        }
    }
}
