//! Typed update values shared by repositories and backend contracts.

/// An update to a nullable field.
///
/// This deliberately replaces nested `Option` values: `Clear` writes an absent
/// value, while `Keep` leaves the existing value untouched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Patch<T> {
    /// Set a non-null value.
    Set(T),
    /// Clear the value.
    Clear,
    /// Keep the existing value.
    #[default]
    Keep,
}

impl<T> Patch<T> {
    /// Transform a value to set while preserving `Clear` and `Keep`.
    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> Patch<U> {
        match self {
            Self::Set(value) => Patch::Set(map(value)),
            Self::Clear => Patch::Clear,
            Self::Keep => Patch::Keep,
        }
    }
}

/// An update to a required field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RequiredPatch<T> {
    /// Set a replacement value.
    Set(T),
    /// Keep the existing value.
    #[default]
    Keep,
}

impl<T> RequiredPatch<T> {
    /// Transform a value to set while preserving `Keep`.
    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> RequiredPatch<U> {
        match self {
            Self::Set(value) => RequiredPatch::Set(map(value)),
            Self::Keep => RequiredPatch::Keep,
        }
    }
}
