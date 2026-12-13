//! Throwaway generator for the old NetStacks Terminal fixture database.
use netstacks_credential_vault::{CredentialVault, MasterKey};
use rusqlite::{params, Connection};

const PASSWORD: &str = "old-master-password-2026";
const SALT_A: [u8; 32] = [0xA5; 32];
const SALT_B: [u8; 32] = [0x5A; 32];
const TS: &str = "2026-01-02 03:04:05";

fn vault(salt: &[u8; 32]) -> CredentialVault {
    MasterKey::derive(PASSWORD.as_bytes(), salt)
        .expect("derive")
        .create_vault()
        .expect("vault")
}

fn blob(v: &CredentialVault, salt: &[u8; 32], plain: &str) -> Vec<u8> {
    let mut out = salt.to_vec();
    out.extend(v.encrypt(plain.as_bytes()).expect("encrypt"));
    out
}

fn id(letter: char, n: u32) -> String {
    format!("{letter}0000000-0000-4000-8000-{n:012}")
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: old-vault-fixture <output.db>");
    let _ = std::fs::remove_file(&path);
    let db = Connection::open(&path).expect("open");
    db.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
    db.execute_batch(include_str!("../schema.sql")).expect("schema");
    db.execute_batch(
        "ALTER TABLE sessions ADD COLUMN protocol TEXT DEFAULT 'ssh';
         ALTER TABLE sessions ADD COLUMN legacy_ssh INTEGER DEFAULT 0;",
    )
    .expect("migrations");

    let va = vault(&SALT_A);
    let vb = vault(&SALT_B);
    let a = |s: &str| blob(&va, &SALT_A, s);
    let (f1, f2, f3, f4) = (id('f', 1), id('f', 2), id('f', 3), id('f', 4));
    let (p1, p2, p3, p4) = (id('p', 1), id('p', 2), id('p', 3), id('p', 4));
    let j1 = id('j', 1);
    let (s1, s2, s3, s4) = (id('s', 1), id('s', 2), id('s', 3), id('s', 4));
    let t1 = id('t', 1);

    db.execute(
        "INSERT INTO vault_config (id, verification_data, created_at) VALUES (1, ?1, ?2)",
        params![a("COCKPIT_VAULT_OK"), TS],
    )
    .unwrap();

    for (i, name, parent, sort, scope) in [
        (&f1, "Lab", None, 0, "session"),
        (&f2, "Core", Some(&f1), 0, "session"),
        (&f3, "Edge", None, 1, "session"),
        (&f4, "Maps", None, 0, "topology"),
    ] {
        db.execute(
            "INSERT INTO folders (id,name,parent_id,sort_order,scope,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?6)",
            params![i, name, parent, sort, scope, TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO credential_profiles (id,name,username,auth_type,key_path,port,keepalive_interval,connection_timeout,terminal_theme,default_font_size,default_font_family,scrollback_lines,local_echo,auto_reconnect,reconnect_delay,cli_flavor,auto_commands,jump_host_id,jump_session_id,created_at,updated_at)
         VALUES (?1,'Lab Admin','admin','password',NULL,22,20,15,'dracula',13,'Fira Code',5000,0,1,7,'cisco-ios','[\"terminal length 0\"]',?2,NULL,?3,?3)",
        params![p1, j1, TS],
    )
    .unwrap();
    for (i, name, user, auth, key, port) in [
        (&p2, "Key Profile", "ops", "key", Some("/home/casey/.ssh/id_lab_missing"), 2200),
        (&p3, "Key On Disk", "ops2", "key", Some("KEYPATH_PLACEHOLDER"), 22),
        (&p4, "Console Server", "console", "password", None, 22),
    ] {
        db.execute(
            "INSERT INTO credential_profiles (id,name,username,auth_type,key_path,port,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?7)",
            params![i, name, user, auth, key, port, TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO jump_hosts (id,name,host,port,profile_id,created_at,updated_at) VALUES (?1,'Bastion','bastion.lab.example',2222,?2,?3,?3)",
        params![j1, p4, TS],
    )
    .unwrap();

    for (i, json) in [
        (&p1, r#"{"password":"OLDSECRET-pw-lab-admin","key_passphrase":null,"snmp_communities":["OLDSECRET-snmp-ro","OLDSECRET-snmp-rw"]}"#),
        (&p2, r#"{"password":null,"key_passphrase":"OLDSECRET-passphrase-ops","snmp_communities":null}"#),
        (&p3, r#"{"password":null,"key_passphrase":"OLDSECRET-passphrase-ops2","snmp_communities":null}"#),
        (&p4, r#"{"password":"OLDSECRET-pw-console","key_passphrase":null,"snmp_communities":null}"#),
    ] {
        db.execute(
            "INSERT INTO profile_credentials (profile_id,encrypted_data,created_at,updated_at) VALUES (?1,?2,?3,?3)",
            params![i, a(json), TS],
        )
        .unwrap();
    }

    let pf = r#"[{"id":"pf1","forward_type":"local","local_port":8443,"remote_host":"10.0.0.9","remote_port":443,"bind_address":"127.0.0.1","enabled":true},{"id":"pf2","forward_type":"dynamic","local_port":1080,"remote_host":null,"remote_port":null,"bind_address":null,"enabled":false},{"id":"pf3","forward_type":"remote","local_port":2222,"remote_host":"127.0.0.1","remote_port":22,"bind_address":"0.0.0.0","enabled":true}]"#;
    db.execute(
        "INSERT INTO sessions (id,name,folder_id,host,port,username,auth_type,key_path,color,icon,sort_order,created_at,updated_at,auto_reconnect,reconnect_delay,scrollback_lines,local_echo,font_size_override,font_family,profile_id,cli_flavor,terminal_theme,jump_host_id,jump_session_id,port_forwards,auto_commands,sftp_start_path,console_host,console_port,console_protocol,console_profile_id,console_legacy_ssh,protocol,legacy_ssh)
         VALUES (?1,'core-rtr1',?2,'10.0.0.1',22,'admin','password',NULL,'#ff0000','router',1,?3,?3,1,9,20000,1,12,'JetBrains Mono',?4,'cisco-ios','nord',?5,NULL,?6,'[\"show version\",\"terminal length 0\"]','flash:/','ts.lab.example',7001,'telnet',?7,0,'ssh',1)",
        params![s1, f2, TS, p1, j1, pf, p4],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (id,name,folder_id,host,port,username,auth_type,key_path,sort_order,created_at,updated_at,auto_reconnect,scrollback_lines,profile_id,jump_host_id,jump_session_id,cli_flavor,terminal_theme,protocol,legacy_ssh)
         VALUES (?1,'edge-sw1',?2,'10.0.1.1',22,'ops','key','/home/casey/.ssh/id_lab_missing',2,?3,?3,0,10000,?4,NULL,?5,'juniper','unknown-theme-xyz','ssh',0)",
        params![s2, f3, TS, p2, s1],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (id,name,folder_id,host,port,username,auth_type,created_at,updated_at,profile_id,cli_flavor,terminal_theme,protocol)
         VALUES (?1,'legacy-telnet',NULL,'old-sw.lab.example',23,'admin','password',?2,?2,?3,'auto',NULL,'telnet')",
        params![s3, TS, p1],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (id,name,folder_id,host,port,username,auth_type,created_at,updated_at,profile_id,protocol)
         VALUES (?1,'no-profile-box',?2,'10.0.2.2',22,'root','password',?3,?3,NULL,'ssh')",
        params![s4, f1, TS],
    )
    .unwrap();

    for (i, json) in [
        (&s1, r#"{"password":"OLDSECRET-pw-session-override","key_passphrase":null,"snmp_communities":null}"#),
        (&s3, r#"{"password":null,"key_passphrase":"OLDSECRET-passphrase-session","snmp_communities":null}"#),
    ] {
        db.execute(
            "INSERT INTO credentials (session_id,encrypted_data,created_at,updated_at) VALUES (?1,?2,?3,?3)",
            params![i, a(json), TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO tunnels (id,name,host,port,profile_id,jump_host_id,jump_session_id,forward_type,local_port,bind_address,remote_host,remote_port,auto_start,auto_reconnect,max_retries,enabled,created_at,updated_at)
         VALUES (?1,'db-tunnel','db.lab.example',22,?2,?3,NULL,'local',15432,'127.0.0.1','10.9.0.5',5432,1,1,5,1,?4,?4)",
        params![t1, p1, j1, TS],
    )
    .unwrap();

    for (n, sess, name, cmd, sort) in [
        (1, None, "show ver", "show version", 0),
        (2, Some(&s1), "show ip int", "show ip interface brief", 1),
    ] {
        db.execute(
            "INSERT INTO snippets (id,session_id,name,command,sort_order,created_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id('n', n), sess, name, cmd, sort, TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO mapped_keys (id,key_combo,command,description,is_secret,command_encrypted,created_at) VALUES (?1,'Ctrl+Shift+1','uptime','Uptime',0,NULL,?2)",
        params![id('m', 1), TS],
    )
    .unwrap();
    db.execute(
        "INSERT INTO mapped_keys (id,key_combo,command,description,is_secret,command_encrypted,created_at) VALUES (?1,'Ctrl+Shift+2','','Enable',1,?2,?3)",
        params![id('m', 2), a("OLDSECRET-mapped-secret-command"), TS],
    )
    .unwrap();

    for (n, name, pat, re, cs, ww, fg, bg, b, it, ul, cat, prio, en, sess) in [
        (1, "Errors", "error|fail", 1, 0, 0, "#FF0000", None, 1, 0, 0, "Status", 10, 1, None),
        (2, "Core only", "Gi0/1", 0, 1, 1, "#00FF00", Some("#000000"), 0, 1, 1, "Network", 20, 0, Some(&s1)),
    ] {
        db.execute(
            "INSERT INTO highlight_rules (id,name,pattern,is_regex,case_sensitive,whole_word,foreground,background,bold,italic,underline,category,priority,enabled,session_id,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?16)",
            params![id('h', n), name, pat, re, cs, ww, fg, bg, b, it, ul, cat, prio, en, sess, TS],
        )
        .unwrap();
    }

    for (k, data) in [
        ("ai.anthropic", a("OLDSECRET-apikey-anthropic")),
        ("integration.slack", blob(&vb, &SALT_B, "OLDSECRET-apikey-slack-saltB")),
    ] {
        db.execute(
            "INSERT INTO api_keys (key_type,encrypted_data,created_at,updated_at) VALUES (?1,?2,?3,?3)",
            params![k, data, TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO cert_auth_state (id,private_key_encrypted,public_key_openssh,certificate_openssh,cert_expiry,ca_public_key,ca_id,created_at,updated_at)
         VALUES (1,?1,'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFixtureOnlyNotARealKey fixture',NULL,NULL,NULL,'fixture-ca',?2,?2)",
        params![a("OLDSECRET-cert-private-key"), TS],
    )
    .unwrap();

    for (k, v) in [
        ("keybindings", r#"{"quickConnect":{"mac":"Cmd+Shift+K","windows":"Ctrl+Shift+K"},"settings":{"mac":"Cmd+.","windows":"Ctrl+."},"saveDocument":{"mac":"Cmd+Shift+D","windows":"Ctrl+Shift+D"}}"#),
        ("ai.terminal_mode", "chat"),
        ("workspace-defaults", "{}"),
    ] {
        db.execute(
            "INSERT INTO settings (key,value,updated_at) VALUES (?1,?2,?3)",
            params![k, v, TS],
        )
        .unwrap();
    }

    db.execute(
        "INSERT INTO connection_history (id,session_id,host,port,username,connected_at,disconnected_at,duration_seconds) VALUES ('c0000000-0000-4000-8000-000000000001',?1,'10.0.0.1',22,'admin',?2,?2,60)",
        params![s1, TS],
    )
    .unwrap();
    db.execute(
        "INSERT INTO recordings (id,session_id,name,file_path,created_at,updated_at) VALUES ('r0000000-0000-4000-8000-000000000001',?1,'rec1','/home/casey/recordings/x.cast',?2,?2)",
        params![s1, TS],
    )
    .unwrap();
    db.execute(
        "INSERT INTO clips (id,text,created_at) VALUES ('k0000000-0000-4000-8000-000000000001','OLDSECRET-clip-text-not-imported',?1)",
        params![TS],
    )
    .unwrap();

    db.execute_batch("PRAGMA journal_mode=DELETE; VACUUM;").unwrap();
    let fk: i64 = db
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 0, "dangling references");
    drop(db);

    // Self-check.
    let db = Connection::open(&path).unwrap();
    let count = |t: &str| -> i64 {
        db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap()
    };
    for t in [
        "folders", "credential_profiles", "profile_credentials", "jump_hosts", "sessions",
        "credentials", "tunnels", "snippets", "mapped_keys", "highlight_rules", "api_keys",
        "cert_auth_state", "settings", "connection_history", "recordings", "clips",
    ] {
        println!("{t}: {}", count(t));
    }
    let v: Vec<u8> = db
        .query_row("SELECT verification_data FROM vault_config WHERE id=1", [], |r| r.get(0))
        .unwrap();
    let salt: [u8; 32] = v[..32].try_into().unwrap();
    let plain = vault(&salt).decrypt(&v[32..]).expect("decrypt verification");
    assert_eq!(plain, b"COCKPIT_VAULT_OK");
    println!("ok");
}
