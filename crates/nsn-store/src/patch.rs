//! Typed update values that distinguish clearing a column from leaving it alone.

/// An update to a nullable column.
///
/// This deliberately replaces nested `Option` values: `Clear` writes SQL `NULL`,
/// while `Keep` omits the column from the `UPDATE` statement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Patch<T> {
    /// Write a non-null value.
    Set(T),
    /// Write SQL `NULL`.
    Clear,
    /// Do not modify the column.
    #[default]
    Keep,
}

/// An update to a required column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RequiredPatch<T> {
    /// Write a replacement value.
    Set(T),
    /// Do not modify the column.
    #[default]
    Keep,
}
