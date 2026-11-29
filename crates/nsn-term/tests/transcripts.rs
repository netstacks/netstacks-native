//! Recorded device-output rendering tests.

use nsn_term::TerminalModel;

struct Transcript {
    name: &'static str,
    input: &'static [u8],
    expected: &'static str,
}

const TRANSCRIPTS: &[Transcript] = &[
    Transcript {
        name: "cisco_interfaces",
        input: include_bytes!("transcripts/cisco_interfaces.ansi"),
        expected: include_str!("transcripts/cisco_interfaces.expected.txt"),
    },
    Transcript {
        name: "junos_chassis",
        input: include_bytes!("transcripts/junos_chassis.ansi"),
        expected: include_str!("transcripts/junos_chassis.expected.txt"),
    },
    Transcript {
        name: "linux_shell",
        input: include_bytes!("transcripts/linux_shell.ansi"),
        expected: include_str!("transcripts/linux_shell.expected.txt"),
    },
];

#[test]
fn recorded_device_transcripts_render_expected_text() {
    for transcript in TRANSCRIPTS {
        let mut terminal = TerminalModel::new(80, 16, 100);
        terminal.feed(transcript.input);
        let rendered = terminal.snapshot().plain_text();
        assert_eq!(
            rendered.trim_end_matches('\n'),
            transcript.expected.trim_end(),
            "transcript {}",
            transcript.name,
        );
    }
}
