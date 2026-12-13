//! The credentials-only scrubber against the forms of `docs/03` §4.3.
//!
//! Each case is a line a device prints or a user copies, with the secret
//! marked. The merge gate is zero misses: the secret must be gone and the text
//! that names the credential must stay.

use nsn_ai::scrub_credentials;

/// One corpus line: the text, the secret in it, and what must survive.
struct Form {
    rule: &'static str,
    family: &'static str,
    text: &'static str,
    secret: &'static str,
    kept: &'static str,
}

const fn form(
    rule: &'static str,
    family: &'static str,
    text: &'static str,
    secret: &'static str,
    kept: &'static str,
) -> Form {
    Form {
        rule,
        family,
        text,
        secret,
        kept,
    }
}

const CORPUS: &[Form] = &[
    // 1. Enable secrets.
    form(
        "1",
        "IOS",
        "enable secret 9 $9$cNdu7Oo2YQ7X4h$H1fq0e",
        "$9$cNdu7Oo2YQ7X4h$H1fq0e",
        "enable secret 9 ",
    ),
    form(
        "1",
        "IOS",
        "enable secret 5 $1$mERr$hx5rVt7rPNoS4wqbXKX7m0",
        "$1$mERr$hx5rVt7rPNoS4wqbXKX7m0",
        "enable secret 5 ",
    ),
    form(
        "1",
        "IOS",
        "enable password 7 094F471A1A0A",
        "094F471A1A0A",
        "enable password 7 ",
    ),
    form(
        "1",
        "IOS XR",
        "enable secret MySecretPhrase",
        "MySecretPhrase",
        "enable secret ",
    ),
    form(
        "1",
        "NX-OS",
        "ENABLE SECRET 5 $5$abcdefgh$xyz",
        "$5$abcdefgh$xyz",
        "ENABLE SECRET 5 ",
    ),
    // 2. Line passwords.
    form(
        "2",
        "IOS",
        " password 7 0822455D0A16",
        "0822455D0A16",
        " password 7 ",
    ),
    form(
        "2",
        "IOS",
        " password 0 cisco123",
        "cisco123",
        " password 0 ",
    ),
    // 3. Local users.
    form(
        "3",
        "IOS",
        "username admin privilege 15 secret 9 $9$AbCdEf$GhIjKl",
        "$9$AbCdEf$GhIjKl",
        "secret 9 ",
    ),
    form(
        "3",
        "IOS",
        "username ops password 7 13061E010803",
        "13061E010803",
        "username ops password 7 ",
    ),
    form(
        "3",
        "NX-OS",
        "username netops password Sup3rS3cret role network-admin",
        "Sup3rS3cret",
        "username netops password ",
    ),
    form(
        "3",
        "IOS XR",
        "username root secret 10 $6$salt$hashhashhash",
        "$6$salt$hashhashhash",
        "username root secret 10 ",
    ),
    // 4. SNMP communities.
    form(
        "4",
        "IOS",
        "snmp-server community Tr0ub4dor RO",
        "Tr0ub4dor",
        "snmp-server community ",
    ),
    form(
        "4",
        "EOS",
        "snmp-server community Wr1teMe rw",
        "Wr1teMe",
        "snmp-server community ",
    ),
    form(
        "4",
        "NX-OS",
        "SNMP-SERVER COMMUNITY pub1icStr RO",
        "pub1icStr",
        "SNMP-SERVER COMMUNITY ",
    ),
    // 5. SNMPv3 keys.
    form(
        "5",
        "IOS",
        "snmp-server user u1 g1 v3 auth sha AuthPassw0rd priv aes 128 PrivPassw0rd",
        "AuthPassw0rd",
        "auth sha ",
    ),
    form(
        "5",
        "IOS",
        "snmp-server user u1 g1 v3 auth sha AuthPassw0rd priv aes 128 PrivPassw0rd",
        "PrivPassw0rd",
        "priv aes 128 ",
    ),
    form(
        "5",
        "NX-OS",
        "snmp-server user u2 network-admin auth md5 0xdeadbeef priv des 0xfeedface",
        "0xfeedface",
        "priv des ",
    ),
    form(
        "5",
        "EOS",
        "snmp-server user u3 g3 v3 auth sha256 Sh4256Key priv aes256 Aes256Key",
        "Aes256Key",
        "priv aes256 ",
    ),
    // 6. TACACS+ and RADIUS keys.
    form(
        "6",
        "IOS",
        "tacacs-server host 10.1.1.1 key 7 060506324F41",
        "060506324F41",
        "tacacs-server host 10.1.1.1 key 7 ",
    ),
    form(
        "6",
        "IOS",
        "radius-server key R4diusSecret",
        "R4diusSecret",
        "radius-server key ",
    ),
    form(
        "6",
        "NX-OS",
        "tacacs-server key TacacsK3y",
        "TacacsK3y",
        "tacacs-server key ",
    ),
    form(
        "6",
        "EOS",
        "radius-server host 192.0.2.7 key 7 0207165218",
        "0207165218",
        "key 7 ",
    ),
    form(
        "6",
        "IOS XR",
        "tacacs-server host 10.9.9.9 port 49 key 7 08314D5D1A",
        "08314D5D1A",
        "port 49 key 7 ",
    ),
    // 7. Key chains.
    form(
        "7",
        "IOS",
        " key-string 7 110A1016141D5A5E57",
        "110A1016141D5A5E57",
        " key-string 7 ",
    ),
    form(
        "7",
        "IOS",
        " key-string ClearTextKey",
        "ClearTextKey",
        " key-string ",
    ),
    form(
        "7",
        "IOS XR",
        " key-string password 060506324F41584B56",
        "060506324F41584B56",
        "key-string password ",
    ),
    // 8. Routing protocol keys.
    form(
        "8",
        "IOS",
        " ip ospf authentication-key OspfK3y",
        "OspfK3y",
        "ip ospf authentication-key ",
    ),
    form(
        "8",
        "IOS",
        " ip ospf message-digest-key 1 md5 7 0822455D0A16",
        "0822455D0A16",
        "message-digest-key 1 md5 7 ",
    ),
    form(
        "8",
        "IOS",
        " neighbor 192.0.2.9 password 7 02050D480809",
        "02050D480809",
        "neighbor 192.0.2.9 password 7 ",
    ),
    form(
        "8",
        "IOS",
        " isis password IsisP4ss",
        "IsisP4ss",
        " isis password ",
    ),
    form(
        "8",
        "EOS",
        "   neighbor 198.51.100.4 password 7 070C285F4D06",
        "070C285F4D06",
        "password 7 ",
    ),
    // 9. Junos.
    form(
        "9",
        "Junos",
        r#"secret "$9$HqfQ6/tuOhSyKX7NbwgJz36"; ## SECRET-DATA"#,
        "$9$HqfQ6/tuOhSyKX7NbwgJz36",
        r#"secret ""#,
    ),
    form(
        "9",
        "Junos",
        r#"encrypted-password "$6$rounds=5000$saltsalt$hashhashhash"; ## SECRET-DATA"#,
        "$6$rounds=5000$saltsalt$hashhashhash",
        r#"encrypted-password ""#,
    ),
    form(
        "9",
        "Junos",
        r#"authentication-key "$9$Fv3nCuOcSyKM8cyW87sY2DQ";"#,
        "$9$Fv3nCuOcSyKM8cyW87sY2DQ",
        r#"authentication-key ""#,
    ),
    form(
        "9",
        "Junos",
        r#"set system root-authentication encrypted-password "$1$abcdefgh$xyzxyzxyz""#,
        "$1$abcdefgh$xyzxyzxyz",
        "root-authentication encrypted-password ",
    ),
    // 10. EOS secrets.
    form(
        "10",
        "EOS",
        "username admin role network-admin secret sha512 $6$abcdef$ghijklmnop",
        "$6$abcdef$ghijklmnop",
        "secret sha512 ",
    ),
    form(
        "10",
        "EOS",
        "enable secret sha512 $6$Qw3r7y$Zx9v8b7n",
        "$6$Qw3r7y$Zx9v8b7n",
        "enable secret sha512 ",
    ),
    form(
        "10",
        "EOS",
        "management api http-commands secret 5 $1$xyz$abc",
        "$1$xyz$abc",
        "secret 5 ",
    ),
    // 11. PAN-OS.
    form(
        "11",
        "PAN-OS",
        "<password>$1$cdfhgnkq$A7jY6RuuMrvRvXdMVdPnZ1</password>",
        "$1$cdfhgnkq$A7jY6RuuMrvRvXdMVdPnZ1",
        "<password>",
    ),
    form(
        "11",
        "PAN-OS",
        "<key>LUFRPT1SVEpaOUxtU3VGaWtXMFNFYVBPTitKS1Q4RHM=</key>",
        "LUFRPT1SVEpaOUxtU3VGaWtXMFNFYVBPTitKS1Q4RHM=",
        "<key>",
    ),
    // 12. PEM blocks.
    form(
        "12",
        "any",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU\n-----END OPENSSH PRIVATE KEY-----",
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU",
        "[PRIVATE-KEY-REDACTED]",
    ),
    form(
        "12",
        "any",
        "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAxyz\n-----END RSA PRIVATE KEY-----",
        "MIIEowIBAAKCAQEAxyz",
        "[PRIVATE-KEY-REDACTED]",
    ),
    form(
        "12",
        "any",
        "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG\n",
        "MIIEvQIBADANBgkqhkiG",
        "[PRIVATE-KEY-REDACTED]",
    ),
    form(
        "12",
        "any",
        "-----BEGIN CERTIFICATE-----\nMIIDdzCCAl+gAwIBAgIEAgAAuTANBgkqhkiG9w0B\n-----END CERTIFICATE-----",
        "MIIDdzCCAl+gAwIBAgIEAgAAuTANBgkqhkiG9w0B",
        "[CERTIFICATE-REDACTED]",
    ),
    // 13. API keys and tokens.
    form(
        "13",
        "any",
        "api_key = sk-ant-api03-AbCdEfGhIjKlMnOpQrSt",
        "sk-ant-api03-AbCdEfGhIjKlMnOpQrSt",
        "api_key = ",
    ),
    form(
        "13",
        "any",
        "bearer: 0123456789abcdef0123456789abcdef",
        "0123456789abcdef0123456789abcdef",
        "bearer: ",
    ),
    form(
        "13",
        "any",
        r#"access-token="ghp_abcdefghijklmnopqrstuvwx""#,
        "ghp_abcdefghijklmnopqrstuvwx",
        "access-token=",
    ),
    // 14. AWS.
    form(
        "14",
        "any",
        "export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE",
        "AKIAIOSFODNN7EXAMPLE",
        "[AWS-KEY-REDACTED]",
    ),
    form(
        "14",
        "any",
        "aws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "aws_secret_access_key = ",
    ),
    // 15. Generic assignments.
    form("15", "any", "password=Hunter2!", "Hunter2!", "password="),
    form(
        "15",
        "any",
        "PASSWD: s3cr3t-value",
        "s3cr3t-value",
        "PASSWD: ",
    ),
    form(
        "15",
        "any",
        "mysql --user=root pwd = rootpw",
        "rootpw",
        "pwd = ",
    ),
    form(
        "15",
        "any",
        "shared-key = 0x1f2e3d4c",
        "0x1f2e3d4c",
        "shared-key = ",
    ),
    form(
        "15",
        "any",
        "pre_shared_key: IpsecPskValue",
        "IpsecPskValue",
        "pre_shared_key: ",
    ),
    form("15", "any", "secret=abc123def", "abc123def", "secret="),
    // Forms added in M3-T1 (2b, 8b, 8c, 9d of the table).
    form(
        "2",
        "IOS",
        "line vty 0 4\n password cisco123\n login",
        "cisco123",
        " password ",
    ),
    form(
        "2",
        "NX-OS",
        "line console\n  password 0 Sup3rS3cret",
        "Sup3rS3cret",
        "password 0 ",
    ),
    form(
        "8",
        "IOS",
        "ntp authentication-key 1 md5 NtpKey123",
        "NtpKey123",
        "ntp authentication-key 1 md5 ",
    ),
    form(
        "8",
        "IOS XR",
        "crypto isakmp key VpnPsk123 address 203.0.113.9",
        "VpnPsk123",
        "crypto isakmp key ",
    ),
    form(
        "9",
        "Junos",
        "pre-shared-key ascii-text \"$9$qPQ3nCuO1hrK\";",
        "$9$qPQ3nCuO1hrK",
        "pre-shared-key ascii-text \"",
    ),
];

#[test]
fn every_corpus_form_loses_its_secret_and_keeps_its_prefix() {
    for form in CORPUS {
        let scrubbed = scrub_credentials(form.text);
        assert!(
            !scrubbed.text.contains(form.secret),
            "rule {} ({}) missed a secret in {:?}: got {:?}",
            form.rule,
            form.family,
            form.text,
            scrubbed.text
        );
        assert!(
            scrubbed.text.contains(form.kept),
            "rule {} ({}) lost {:?} from {:?}: got {:?}",
            form.rule,
            form.family,
            form.kept,
            form.text,
            scrubbed.text
        );
        assert!(
            scrubbed.redactions >= 1,
            "rule {} counted nothing",
            form.rule
        );
    }
}

#[test]
fn every_rule_number_of_the_slice_has_corpus_forms() {
    for rule in [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
    ] {
        let count = CORPUS.iter().filter(|form| form.rule == rule).count();
        assert!(count >= 2, "rule {rule} has {count} corpus forms");
    }
    // Every device family named in docs/03 section 8 is represented.
    for family in ["IOS", "IOS XR", "Junos", "EOS", "PAN-OS", "NX-OS"] {
        assert!(CORPUS.iter().any(|form| form.family == family), "{family}");
    }
}

#[test]
fn a_whole_device_configuration_is_scrubbed_in_one_pass() {
    let config = "\
hostname core-rtr-01
enable secret 9 $9$cNdu7Oo2YQ7X4h$H1fq0e
username admin privilege 15 secret 9 $9$AbCdEf$GhIjKl
snmp-server community Tr0ub4dor RO
tacacs-server host 10.1.1.1 key 7 060506324F41
interface GigabitEthernet0/1
 ip address 10.0.0.1 255.255.255.0
 ip ospf message-digest-key 1 md5 7 0822455D0A16
line vty 0 4
 password 7 0822455D0A16
";
    let scrubbed = scrub_credentials(config);
    for secret in [
        "cNdu7Oo2YQ7X4h",
        "AbCdEf",
        "Tr0ub4dor",
        "060506324F41",
        "0822455D0A16",
    ] {
        assert!(!scrubbed.text.contains(secret), "{secret} survived");
    }
    for kept in [
        "hostname core-rtr-01",
        "ip address 10.0.0.1 255.255.255.0",
        "interface GigabitEthernet0/1",
    ] {
        assert!(scrubbed.text.contains(kept), "{kept} was altered");
    }
    assert_eq!(scrubbed.redactions, 6);
}

#[test]
fn ordinary_device_output_is_left_alone() {
    for text in [
        "GigabitEthernet0/1 is up, line protocol is up",
        "show running-config | include snmp",
        "Password:",
        "% Authentication failed",
        "Last login: Mon Nov 30 08:00:00 from 10.0.0.5",
        "ip route 0.0.0.0 0.0.0.0 192.0.2.1",
        "Sending 5, 100-byte ICMP Echos to 10.0.0.2, timeout is 2 seconds:",
    ] {
        assert_eq!(scrub_credentials(text).text, text, "{text}");
    }
}
