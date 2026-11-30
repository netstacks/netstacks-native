//! Backend feature capabilities.

bitflags::bitflags! {
    /// Features a backend can serve for its tabs right now.
    ///
    /// The set is re-read after sign-in and capability changes. UI elements for
    /// absent capabilities are hidden rather than disabled.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Capabilities: u16 {
        /// SSH File Transfer Protocol browser and transfers.
        const SFTP = 1 << 0;
        /// Local, remote, and dynamic port forwards.
        const TUNNELS = 1 << 1;
        /// Physical serial-port sessions.
        const SERIAL = 1 << 2;
        /// Local shell sessions.
        const LOCAL_SHELL = 1 << 3;
        /// Session recording storage and playback.
        const RECORDINGS = 1 << 4;
        /// Read-only controller session sharing.
        const SHARE = 1 << 5;
        /// Multi-send and bulk input.
        const BULK = 1 << 6;
        /// Sanitized AI assistant completions.
        const ASSISTANT = 1 << 7;
        /// Topology view creation and editing.
        const TOPOLOGY_EDIT = 1 << 8;
        /// Live topology updates and overlays.
        const TOPOLOGY_LIVE = 1 << 9;
        /// Explicit host-key pinning.
        const HOST_KEY_PIN = 1 << 10;
        /// Credential reveal, where policy permits it.
        const CREDENTIAL_REVEAL = 1 << 11;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_the_twelve_architecture_flags_are_defined() {
        let expected = [
            Capabilities::SFTP,
            Capabilities::TUNNELS,
            Capabilities::SERIAL,
            Capabilities::LOCAL_SHELL,
            Capabilities::RECORDINGS,
            Capabilities::SHARE,
            Capabilities::BULK,
            Capabilities::ASSISTANT,
            Capabilities::TOPOLOGY_EDIT,
            Capabilities::TOPOLOGY_LIVE,
            Capabilities::HOST_KEY_PIN,
            Capabilities::CREDENTIAL_REVEAL,
        ];
        assert_eq!(Capabilities::all().bits(), 0x0fff);
        for capability in expected {
            assert!(Capabilities::all().contains(capability));
        }
    }

    #[test]
    fn set_operations_and_unknown_bits_behave_as_a_closed_set() {
        let mut capabilities = Capabilities::SFTP | Capabilities::ASSISTANT;
        assert!(capabilities.contains(Capabilities::SFTP));
        assert!(capabilities.intersects(Capabilities::SFTP | Capabilities::SERIAL));
        assert!(!capabilities.contains(Capabilities::SERIAL));

        capabilities.insert(Capabilities::TOPOLOGY_LIVE);
        assert_eq!(
            capabilities.difference(Capabilities::SFTP),
            Capabilities::ASSISTANT | Capabilities::TOPOLOGY_LIVE
        );
        capabilities.remove(Capabilities::ASSISTANT);
        assert_eq!(
            capabilities,
            Capabilities::SFTP | Capabilities::TOPOLOGY_LIVE
        );
        assert_eq!(
            Capabilities::from_bits(0x8000),
            None,
            "unknown controller flags must be ignored"
        );
        assert_eq!(Capabilities::from_bits_truncate(0x8001), Capabilities::SFTP);
    }
}
