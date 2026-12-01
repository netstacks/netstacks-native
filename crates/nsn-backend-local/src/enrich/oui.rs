//! The bundled IEEE OUI table: who a MAC address was assigned to.
//!
//! `data/oui.tsv` is the IEEE Registration Authority's MA-L, MA-M and MA-S
//! public listings (`data/OUI-PROVENANCE.md` says where from, when, and under
//! what terms). A lookup takes the longest prefix that is assigned: an MA-S
//! block (36 bits, nine hex digits) over an MA-M block (28 bits, seven) over
//! an MA-L block (24 bits, six). The old app folded MA-M and MA-S into their
//! MA-L parent; that told the user the parent's vendor for a device that
//! belongs to someone else.

use std::sync::OnceLock;

/// The table as bundled.
static BUNDLED: &str = include_str!("../../data/oui.tsv");

/// The prefix length in hex digits of each registry, longest first.
const REGISTRIES: [(usize, &str); 3] = [(9, "MA-S"), (7, "MA-M"), (6, "MA-L")];

/// One assignment: a prefix and the organisation that holds it.
type Entry = (&'static str, &'static str);

/// Who a MAC address block is assigned to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Vendor {
    /// The registry that made the assignment: `MA-L`, `MA-M` or `MA-S`.
    pub registry: &'static str,
    /// The assigned prefix, in upper-case hex.
    pub block: &'static str,
    /// The organisation's name as the registry lists it. Private
    /// registrations read `Private`.
    pub organisation: &'static str,
}

/// The assignments of the three registries, sorted for binary search.
#[derive(Debug)]
pub struct OuiTable {
    /// One sorted list per registry, in [`REGISTRIES`] order.
    registries: [Vec<Entry>; 3],
}

impl OuiTable {
    /// The table bundled in the binary, parsed once.
    pub fn bundled() -> &'static Self {
        static TABLE: OnceLock<OuiTable> = OnceLock::new();
        TABLE.get_or_init(|| Self::parse(BUNDLED))
    }

    /// The table in `text`: one `PREFIX<TAB>ORGANISATION` line per assignment.
    /// A line that is not one, or whose prefix has a length no registry uses,
    /// is left out.
    fn parse(text: &'static str) -> Self {
        let mut registries: [Vec<Entry>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for line in text.lines() {
            let Some((prefix, organisation)) = line.split_once('\t') else {
                continue;
            };
            if let Some(index) = REGISTRIES
                .iter()
                .position(|(length, _)| *length == prefix.len())
            {
                registries[index].push((prefix, organisation));
            }
        }
        for registry in &mut registries {
            registry.sort_unstable_by_key(|(prefix, _)| *prefix);
        }
        Self { registries }
    }

    /// How many assignments the table holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.registries.iter().map(Vec::len).sum()
    }

    /// The vendor of `mac` (any form with twelve hex digits), by the longest
    /// assigned prefix.
    pub fn lookup(&self, mac: &str) -> Option<Vendor> {
        let digits: String = mac
            .chars()
            .filter(char::is_ascii_hexdigit)
            .map(|digit| digit.to_ascii_uppercase())
            .collect();
        if digits.len() != 12 {
            return None;
        }
        REGISTRIES
            .iter()
            .zip(&self.registries)
            .find_map(|((length, registry), entries)| {
                let prefix = &digits[..*length];
                let at = entries
                    .binary_search_by_key(&prefix, |(assigned, _)| *assigned)
                    .ok()?;
                let (block, organisation) = entries[at];
                Some(Vendor {
                    registry,
                    block,
                    organisation,
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &'static str) -> OuiTable {
        OuiTable::parse(text)
    }

    #[test]
    fn the_longest_assigned_prefix_wins() {
        let table = table(
            "286FB9\tNokia\n\
             8C1F64000\tSub-assignee of the block\n\
             8C1F640\tMid-size holder\n\
             8C1F64\tParent holder\n\
             8C1F64AFA\tData Electronic Devices\n",
        );
        // An MA-S assignment beats the MA-M and MA-L blocks it sits in.
        let small = table.lookup("8c:1f:64:af:a1:23").expect("MA-S");
        assert_eq!(
            (small.registry, small.block, small.organisation),
            ("MA-S", "8C1F64AFA", "Data Electronic Devices")
        );
        // The MA-M block beats the MA-L block where no MA-S matches.
        let medium = table.lookup("8C:1F:64:00:11:22").expect("MA-M");
        assert_eq!(
            (medium.registry, medium.organisation),
            ("MA-M", "Mid-size holder")
        );
        let large = table.lookup("8c1f.64ff.0000").expect("MA-L");
        assert_eq!(
            (large.registry, large.organisation),
            ("MA-L", "Parent holder")
        );
        assert_eq!(
            table.lookup("28-6F-B9-00-00-01").map(|v| v.organisation),
            Some("Nokia")
        );
    }

    #[test]
    fn an_unassigned_or_malformed_mac_has_no_vendor() {
        let table = table("286FB9\tNokia\n");
        assert_eq!(table.lookup("00:00:00:00:00:00"), None);
        assert_eq!(table.lookup("28:6f:b9:00:00"), None);
        assert_eq!(table.lookup("not a mac"), None);
    }

    #[test]
    fn lines_that_are_not_assignments_are_left_out() {
        let table = table("286FB9\tNokia\nno tab here\n12345\tfive digits\n\n");
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn the_bundled_table_is_complete_and_well_formed() {
        let table = OuiTable::bundled();
        let lines = BUNDLED.lines().count();
        // Every line parsed: none was dropped for its shape.
        assert_eq!(table.len(), lines);
        assert!(lines > 50_000, "{lines} assignments");
        assert!(BUNDLED.lines().all(|line| {
            line.split_once('\t').is_some_and(|(prefix, organisation)| {
                !organisation.is_empty()
                    && prefix
                        .chars()
                        .all(|digit| digit.is_ascii_digit() || ('A'..='F').contains(&digit))
            })
        }));
        // Cisco's first block is in every IEEE listing.
        let cisco = table.lookup("00:00:0c:12:34:56").expect("Cisco");
        assert_eq!((cisco.registry, cisco.block), ("MA-L", "00000C"));
        assert!(
            cisco.organisation.contains("Cisco"),
            "{}",
            cisco.organisation
        );
    }
}
