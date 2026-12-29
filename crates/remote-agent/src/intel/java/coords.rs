//! Strong coordinate newtypes distinguishing 0-based and 1-based line/column indices.
//!
//! Used within `intel::java` to prevent accidental off-by-one conversions between
//! 0-based indices (e.g. LSP / slice offsets) and 1-based indices (e.g. compiler diagnostics
//! and source display positions).

/// 0-based line index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Line0(pub u32);

/// 1-based line index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Line1(pub u32);

/// 0-based column index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Col0(pub u32);

/// 1-based column index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Col1(pub u32);

impl Line0 {
    /// Converts this 0-based line index to a 1-based line index, saturating at `u32::MAX`.
    pub const fn to_1based(self) -> Line1 {
        Line1(self.0.saturating_add(1))
    }

    /// Returns the underlying value as `usize`.
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl Line1 {
    /// Converts this 1-based line index to a 0-based line index, saturating at `0`.
    pub const fn to_0based(self) -> Line0 {
        Line0(self.0.saturating_sub(1))
    }

    /// Converts a 0-based line index to a 1-based line index, returning `None` on overflow.
    pub const fn from_0based_checked(line: Line0) -> Option<Self> {
        match line.0.checked_add(1) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// Returns `true` if this is a valid 1-based line index (`>= 1`).
    pub const fn is_valid(self) -> bool {
        self.0 >= 1
    }

    /// Returns the underlying value as `usize`.
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl Col0 {
    /// Converts this 0-based column index to a 1-based column index, saturating at `u32::MAX`.
    pub const fn to_1based(self) -> Col1 {
        Col1(self.0.saturating_add(1))
    }

    /// Returns the underlying value as `usize`.
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl Col1 {
    /// Converts this 1-based column index to a 0-based column index, saturating at `0`.
    pub const fn to_0based(self) -> Col0 {
        Col0(self.0.saturating_sub(1))
    }

    /// Returns the underlying value as `usize`.
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trips() {
        for raw in [0u32, 1, 42, u32::MAX - 1] {
            let l0 = Line0(raw);
            assert_eq!(l0.to_1based(), Line1(raw + 1));
            assert_eq!(l0.to_1based().to_0based(), l0);
        }
        for raw in [1u32, 2, 100, u32::MAX] {
            let l1 = Line1(raw);
            assert_eq!(l1.to_0based(), Line0(raw - 1));
            assert_eq!(l1.to_0based().to_1based(), l1);
        }
    }

    #[test]
    fn col_round_trips() {
        for raw in [0u32, 1, 7, u32::MAX - 1] {
            let c0 = Col0(raw);
            assert_eq!(c0.to_1based(), Col1(raw + 1));
            assert_eq!(c0.to_1based().to_0based(), c0);
        }
        for raw in [1u32, 2, 80, u32::MAX] {
            let c1 = Col1(raw);
            assert_eq!(c1.to_0based(), Col0(raw - 1));
            assert_eq!(c1.to_0based().to_1based(), c1);
        }
    }

    #[test]
    fn saturation_at_zero_and_max() {
        assert_eq!(Line1(0).to_0based(), Line0(0));
        assert_eq!(Col1(0).to_0based(), Col0(0));

        assert_eq!(Line0(u32::MAX).to_1based(), Line1(u32::MAX));
        assert_eq!(Col0(u32::MAX).to_1based(), Col1(u32::MAX));

        assert_eq!(Line1(u32::MAX).to_0based(), Line0(u32::MAX - 1));
        assert_eq!(Col1(u32::MAX).to_0based(), Col0(u32::MAX - 1));
    }

    #[test]
    fn line1_checked_and_valid() {
        const FIRST: Option<Line1> = Line1::from_0based_checked(Line0(0));
        const MAX: Option<Line1> = Line1::from_0based_checked(Line0(u32::MAX - 1));
        const OVERFLOW: Option<Line1> = Line1::from_0based_checked(Line0(u32::MAX));

        assert_eq!(FIRST, Some(Line1(1)));
        assert_eq!(MAX, Some(Line1(u32::MAX)));
        assert_eq!(OVERFLOW, None);

        assert!(!Line1(0).is_valid());
        assert!(Line1(1).is_valid());
        assert!(Line1(u32::MAX).is_valid());
    }

    #[test]
    fn as_usize_matches_inner() {
        assert_eq!(Line0(0).as_usize(), 0);
        assert_eq!(Line0(12).as_usize(), 12);
        assert_eq!(Line1(1).as_usize(), 1);
        assert_eq!(Line1(12).as_usize(), 12);
        assert_eq!(Col0(0).as_usize(), 0);
        assert_eq!(Col0(5).as_usize(), 5);
        assert_eq!(Col1(1).as_usize(), 1);
        assert_eq!(Col1(5).as_usize(), 5);
    }

    #[test]
    fn ordering() {
        assert!(Line0(0) < Line0(1));
        assert!(Line0(1) < Line0(u32::MAX));
        assert!(Line1(0) < Line1(1));
        assert!(Line1(1) < Line1(2));
        assert!(Col0(0) < Col0(1));
        assert_eq!(Col0(4), Col0(4));
        assert!(Col1(1) < Col1(10));
        assert!(Col1(10) > Col1(2));

        assert!(Line0(3).to_1based() < Line0(4).to_1based());
        assert!(Col1(3).to_0based() < Col1(4).to_0based());
    }
}
