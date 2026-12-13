//! Matching a discovered device to one already in the file.
//!
//! In order: its saved-session link, its chassis id or system name (LLDP or
//! CDP), its management address, then its hostname. The first step that finds
//! exactly one device decides. A step that finds two is **ambiguous**: a new
//! device is made and the caller is told, rather than two devices being merged
//! by guesswork.

use crate::model::{Device, DeviceDraft, State, Timestamp, Topology};

/// A device as discovery saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    /// The facts to create or fill in the device with; `name` is the hostname.
    pub draft: DeviceDraft,
    /// The LLDP or CDP system name, when the neighbour table gave one.
    pub system_name: Option<String>,
}

/// How a candidate matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Match {
    /// Exactly one device matched; its id.
    Found(String),
    /// Nothing matched.
    New,
    /// Two or more devices matched at the same step; their ids.
    Ambiguous(Vec<String>),
}

/// What `Topology::observe` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Observed {
    /// An existing device was updated.
    Matched(String),
    /// A device was created.
    Created(String),
    /// A device was created because the match was ambiguous; the ids it could
    /// have been. The caller shows a warning.
    CreatedAmbiguous {
        /// The new device.
        id: String,
        /// The devices it could have been.
        candidates: Vec<String>,
    },
}

impl Observed {
    /// The id of the device, whichever way it came about.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Matched(id) | Self::Created(id) | Self::CreatedAmbiguous { id, .. } => id,
        }
    }
}

fn same(left: &str, right: &str) -> bool {
    let (left, right) = (left.trim(), right.trim());
    !left.is_empty() && left.eq_ignore_ascii_case(right)
}

fn opt_same(left: Option<&String>, right: Option<&String>) -> bool {
    matches!((left, right), (Some(left), Some(right)) if same(left, right))
}

fn verdict(found: &[&Device]) -> Option<Match> {
    match found {
        [] => None,
        [one] => Some(Match::Found(one.id.clone())),
        many => Some(Match::Ambiguous(
            many.iter().map(|device| device.id.clone()).collect(),
        )),
    }
}

/// Whether `device` matches `candidate` at step `step` (0 session, 1 chassis id
/// or system name, 2 address, 3 hostname).
fn step_matches(step: usize, device: &Device, candidate: &Candidate) -> bool {
    let draft = &candidate.draft;
    match step {
        0 => opt_same(device.session_id.as_ref(), draft.session_id.as_ref()),
        1 => {
            opt_same(device.chassis_id.as_ref(), draft.chassis_id.as_ref())
                || candidate
                    .system_name
                    .as_deref()
                    .is_some_and(|name| same(&device.name, name))
        }
        2 => opt_same(device.address.as_ref(), draft.address.as_ref()),
        _ => same(&device.name, &draft.name),
    }
}

impl Topology {
    /// Find the device a candidate is, by the order in the module description.
    #[must_use]
    pub fn match_device(&self, candidate: &Candidate) -> Match {
        for step in 0..4 {
            let found: Vec<&Device> = self
                .devices
                .iter()
                .filter(|device| step_matches(step, device, candidate))
                .collect();
            if let Some(found) = verdict(&found) {
                return found;
            }
        }
        Match::New
    }

    /// Record that discovery saw `candidate` at `now`: update the device it
    /// matches (marking it present and filling fields it lacked), or add it.
    pub fn observe(&mut self, candidate: Candidate, now: Timestamp) -> Observed {
        match self.match_device(&candidate) {
            Match::Found(id) => {
                if let Some(device) = self.devices.iter_mut().find(|device| device.id == id) {
                    refresh(device, candidate.draft, now);
                }
                Observed::Matched(id)
            }
            Match::New => Observed::Created(self.add_device(candidate.draft, now)),
            Match::Ambiguous(candidates) => Observed::CreatedAmbiguous {
                id: self.add_device(candidate.draft, now),
                candidates,
            },
        }
    }
}

fn refresh(device: &mut Device, draft: DeviceDraft, now: Timestamp) {
    device.last_seen = Some(now);
    device.state = State::Present;
    for (slot, value) in [
        (&mut device.address, draft.address),
        (&mut device.chassis_id, draft.chassis_id),
        (&mut device.session_id, draft.session_id),
        (&mut device.vendor, draft.vendor),
        (&mut device.platform, draft.platform),
    ] {
        if slot.is_none() {
            *slot = value;
        }
    }
    if device.kind == crate::DeviceKind::Unknown {
        device.kind = draft.kind;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str) -> DeviceDraft {
        DeviceDraft {
            name: name.to_owned(),
            ..DeviceDraft::default()
        }
    }

    fn seeded() -> (Topology, String, String) {
        let mut topology = Topology::new("t");
        let mut a = draft("core-1");
        a.address = Some("10.0.0.1".into());
        a.chassis_id = Some("aa:bb:cc:00:00:01".into());
        a.session_id = Some("sess-1".into());
        let a = topology.add_device(a, 1);
        let mut b = draft("core-2");
        b.address = Some("10.0.0.2".into());
        let b = topology.add_device(b, 1);
        (topology, a, b)
    }

    #[test]
    fn the_session_link_wins_over_everything_else() {
        let (topology, a, _) = seeded();
        let mut draft = draft("something-else");
        draft.session_id = Some("sess-1".into());
        draft.address = Some("10.0.0.2".into());
        let candidate = Candidate {
            draft,
            system_name: None,
        };
        assert_eq!(topology.match_device(&candidate), Match::Found(a));
    }

    #[test]
    fn chassis_id_or_system_name_comes_before_address_and_hostname() {
        let (topology, a, b) = seeded();
        let mut by_chassis = draft("x");
        by_chassis.chassis_id = Some("AA:BB:CC:00:00:01".into());
        by_chassis.address = Some("10.0.0.2".into());
        assert_eq!(
            topology.match_device(&Candidate {
                draft: by_chassis,
                system_name: None
            }),
            Match::Found(a)
        );
        let mut by_name = draft("x");
        by_name.address = Some("10.0.0.1".into());
        assert_eq!(
            topology.match_device(&Candidate {
                draft: by_name,
                system_name: Some("CORE-2".into())
            }),
            Match::Found(b)
        );
    }

    #[test]
    fn address_then_hostname() {
        let (topology, a, b) = seeded();
        let mut by_address = draft("x");
        by_address.address = Some("10.0.0.1".into());
        assert_eq!(
            topology.match_device(&Candidate {
                draft: by_address,
                system_name: None
            }),
            Match::Found(a)
        );
        assert_eq!(
            topology.match_device(&Candidate {
                draft: draft("Core-2"),
                system_name: None
            }),
            Match::Found(b)
        );
        assert_eq!(
            topology.match_device(&Candidate {
                draft: draft("edge-9"),
                system_name: None
            }),
            Match::New
        );
    }

    #[test]
    fn two_candidates_create_a_new_device_and_say_so() {
        let (mut topology, a, b) = seeded();
        let mut twin = draft("core-1");
        twin.address = Some("10.0.0.2".into());
        // The hostname matches core-1 only, but the address step runs first and
        // matches core-2 only: that is a clear match, so make a true ambiguity.
        topology.devices[0].address = Some("10.0.0.2".into());
        let observed = topology.observe(
            Candidate {
                draft: twin,
                system_name: None,
            },
            5,
        );
        match observed {
            Observed::CreatedAmbiguous { id, candidates } => {
                assert_eq!(candidates, vec![a, b]);
                assert!(topology.device(&id).is_some());
            }
            other => panic!("expected an ambiguous match, got {other:?}"),
        }
        assert_eq!(topology.devices.len(), 3);
    }

    #[test]
    fn a_matched_device_keeps_its_id_and_name_and_is_present_again() {
        let (mut topology, a, _) = seeded();
        topology.devices[0].state = State::Vanished;
        let mut seen = draft("core-1.example.net");
        seen.session_id = Some("sess-1".into());
        seen.vendor = Some("Arista".into());
        let observed = topology.observe(
            Candidate {
                draft: seen,
                system_name: None,
            },
            9,
        );
        assert_eq!(observed, Observed::Matched(a.clone()));
        let device = topology.device(&a).unwrap();
        assert_eq!(device.name, "core-1");
        assert_eq!(device.state, State::Present);
        assert_eq!(device.last_seen, Some(9));
        assert_eq!(device.first_seen, Some(1));
        assert_eq!(device.vendor.as_deref(), Some("Arista"));
    }
}
