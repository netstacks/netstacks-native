//! The CLI flavour of a session: which vendor's command line is on the other end.

/// Which vendor's command line a session talks to.
///
/// It is the user's declaration: nothing detects it (`docs/00` §16.9.8), so
/// [`CliFlavour::Auto`] means "not said". The command warning and Guard read it
/// to choose their rules, and later tasks read it for SFTP start directories
/// and paste presets.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CliFlavour {
    /// Not declared.
    #[default]
    Auto,
    /// A Linux or Unix shell.
    Linux,
    /// Cisco IOS and IOS-XE.
    CiscoIos,
    /// Cisco IOS-XR.
    CiscoIosXr,
    /// Cisco NX-OS.
    CiscoNxos,
    /// Juniper Junos.
    Juniper,
    /// Arista EOS.
    Arista,
    /// Palo Alto PAN-OS.
    PaloAlto,
    /// Fortinet `FortiOS`.
    Fortinet,
}

impl CliFlavour {
    /// Every flavour, in the order a picker lists them.
    pub const ALL: [Self; 9] = [
        Self::Auto,
        Self::Linux,
        Self::CiscoIos,
        Self::CiscoIosXr,
        Self::CiscoNxos,
        Self::Juniper,
        Self::Arista,
        Self::PaloAlto,
        Self::Fortinet,
    ];

    /// The stored spelling, which is the old app's, so an import keeps it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Linux => "linux",
            Self::CiscoIos => "cisco-ios",
            Self::CiscoIosXr => "cisco-ios-xr",
            Self::CiscoNxos => "cisco-nxos",
            Self::Juniper => "juniper",
            Self::Arista => "arista",
            Self::PaloAlto => "paloalto",
            Self::Fortinet => "fortinet",
        }
    }

    /// The name a picker shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Linux => "Linux or Unix shell",
            Self::CiscoIos => "Cisco IOS or IOS-XE",
            Self::CiscoIosXr => "Cisco IOS-XR",
            Self::CiscoNxos => "Cisco NX-OS",
            Self::Juniper => "Juniper Junos",
            Self::Arista => "Arista EOS",
            Self::PaloAlto => "Palo Alto PAN-OS",
            Self::Fortinet => "Fortinet FortiOS",
        }
    }

    /// The flavour a stored value names. A missing or unknown value is [`CliFlavour::Auto`].
    #[must_use]
    pub fn from_id(id: Option<&str>) -> Self {
        id.and_then(|id| Self::ALL.into_iter().find(|flavour| flavour.id() == id))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::CliFlavour;

    #[test]
    fn every_flavour_round_trips_through_its_stored_spelling() {
        for flavour in CliFlavour::ALL {
            assert_eq!(CliFlavour::from_id(Some(flavour.id())), flavour);
            assert_ne!(flavour.label(), "");
        }
    }

    #[test]
    fn a_missing_or_unknown_value_is_auto() {
        assert_eq!(CliFlavour::from_id(None), CliFlavour::Auto);
        assert_eq!(CliFlavour::from_id(Some("vyos")), CliFlavour::Auto);
        assert_eq!(CliFlavour::from_id(Some("")), CliFlavour::Auto);
    }
}
