#[derive(Debug, Clone)]
pub(super) struct CharSet {
    ascii_lo: u64,
    ascii_hi: u64,
    non_ascii: bool,
}

impl CharSet {
    pub(super) const fn empty() -> Self {
        Self {
            ascii_lo: 0,
            ascii_hi: 0,
            non_ascii: false,
        }
    }

    const fn all() -> Self {
        Self {
            ascii_lo: u64::MAX,
            ascii_hi: u64::MAX,
            non_ascii: true,
        }
    }

    pub(super) fn single(ch: char) -> Self {
        let mut s = Self::empty();
        s.add_char(ch);
        s
    }

    pub(super) fn dot() -> Self {
        let mut s = Self::all();
        s.remove_ascii('\n');
        s.remove_ascii('\r');
        s
    }

    pub(super) fn digits() -> Self {
        Self::range('0', '9')
    }

    pub(super) fn word() -> Self {
        let mut s = Self::range('0', '9');
        s.union_with(&Self::range('A', 'Z'));
        s.union_with(&Self::range('a', 'z'));
        s.add_char('_');
        s
    }

    pub(super) fn whitespace() -> Self {
        let mut s = Self::empty();
        for ch in [' ', '\t', '\n', '\r', '\x0B', '\x0C'] {
            s.add_char(ch);
        }
        s.non_ascii = true;
        s
    }

    pub(super) fn range(start: char, end: char) -> Self {
        let mut s = Self::empty();
        let a = start as u32;
        let b = end as u32;
        if a <= b {
            for cp in a..=b.min(127) {
                if let Some(ch) = char::from_u32(cp) {
                    s.add_char(ch);
                }
            }
            if b >= 128 {
                s.non_ascii = true;
            }
        }
        s
    }

    pub(super) fn add_char(&mut self, ch: char) {
        let cp = ch as u32;
        if cp < 64 {
            self.ascii_lo |= 1u64 << cp;
        } else if cp < 128 {
            self.ascii_hi |= 1u64 << (cp - 64);
        } else {
            self.non_ascii = true;
        }
    }

    fn remove_ascii(&mut self, ch: char) {
        let cp = ch as u32;
        if cp < 64 {
            self.ascii_lo &= !(1u64 << cp);
        } else if cp < 128 {
            self.ascii_hi &= !(1u64 << (cp - 64));
        }
    }

    pub(super) fn union_with(&mut self, other: &Self) {
        self.ascii_lo |= other.ascii_lo;
        self.ascii_hi |= other.ascii_hi;
        self.non_ascii |= other.non_ascii;
    }

    pub(super) fn complement(&self) -> Self {
        Self {
            ascii_lo: !self.ascii_lo,
            ascii_hi: !self.ascii_hi,
            non_ascii: !self.non_ascii,
        }
    }

    pub(super) const fn overlaps(&self, other: &Self) -> bool {
        (self.ascii_lo & other.ascii_lo) != 0
            || (self.ascii_hi & other.ascii_hi) != 0
            || (self.non_ascii && other.non_ascii)
    }
}
