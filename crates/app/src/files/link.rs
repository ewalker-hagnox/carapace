//! What a files tab knows of the connection its remote listing came from. The registry tells
//! only the present state of a connection; the bar over the listing also needs why it ended,
//! and why the last attempt to open it again failed.

use carapace_core::ssh::EndReason;
use gpui_kit::SharedString;

/// What the registry says of the connection now.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub connected: bool,
    /// The last attempt failed.
    pub failed: bool,
    pub end: Option<EndReason>,
    /// The name of the jump host that took it with it at its last end.
    pub jump: Option<String>,
    pub starts: u64,
    pub ends: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Lost,
    Jump(String),
    /// Disconnected by the user.
    User,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Unknown when another screen started the attempt.
    pub reason: Option<SharedString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Down {
    pub cause: Cause,
    /// The last attempt to connect again, when it failed.
    pub failure: Option<Failure>,
    /// The attempts already accounted for.
    starts: u64,
    /// Set while the registry still says connected: a remote call found the connection gone
    /// before its end was told. Its counts of attempts and ends at that moment.
    unheard: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Same,
    /// The connection is down, or something about it changed since.
    Down,
    /// It is open again: what was listed may have changed.
    Back,
}

#[derive(Debug, Default)]
pub struct Link {
    /// The ends told before the connection was last seen up.
    ends: u64,
    down: Option<Down>,
}

fn cause(seen: &Seen) -> Cause {
    match (seen.end, &seen.jump) {
        (Some(EndReason::User), _) => Cause::User,
        (Some(EndReason::Jump) | None, Some(jump)) => Cause::Jump(jump.clone()),
        _ => Cause::Lost,
    }
}

impl Link {
    pub fn up(seen: &Seen) -> Self {
        Self {
            ends: seen.ends,
            down: None,
        }
    }

    pub fn down(&self) -> Option<&Down> {
        self.down.as_ref()
    }

    /// Follows the registry. `own`: this tab's attempt is under way, and will say itself why it
    /// failed.
    pub fn follow(&mut self, seen: &Seen, own: bool) -> Change {
        let ended = seen.ends != self.ends;
        let Some(down) = &mut self.down else {
            // Neither a new attempt nor a failed one means the end: opening another tab starts
            // one on the open connection.
            if !ended && (seen.connected || seen.end.is_none()) {
                return Change::Same;
            }
            self.ends = seen.ends;
            if seen.connected {
                return Change::Back;
            }
            self.down = Some(Down {
                cause: cause(seen),
                failure: None,
                starts: seen.starts,
                unheard: None,
            });
            return Change::Down;
        };
        if !seen.connected
            || down
                .unheard
                .is_some_and(|at| at != (seen.starts, seen.ends))
        {
            down.unheard = None;
        }
        if seen.connected && down.unheard.is_none() {
            *self = Self::up(seen);
            return Change::Back;
        }
        if ended {
            self.ends = seen.ends;
            down.cause = cause(seen);
            down.failure = None;
        }
        if seen.failed && !own && down.starts != seen.starts {
            down.starts = seen.starts;
            down.failure = Some(Failure { reason: None });
        }
        Change::Down
    }

    /// A remote call found no connection.
    pub fn lost(&mut self, seen: &Seen) {
        if self.down.is_none() {
            self.down = Some(Down {
                cause: Cause::Lost,
                failure: None,
                starts: seen.starts,
                unheard: seen.connected.then_some((seen.starts, seen.ends)),
            });
        }
    }

    /// This tab's own attempt failed.
    pub fn failed(&mut self, reason: impl Into<SharedString>, seen: &Seen) {
        if let Some(down) = &mut self.down {
            down.starts = seen.starts;
            down.failure = Some(Failure {
                reason: Some(reason.into()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Seen {
        Seen {
            connected: true,
            starts: 2,
            ..Seen::default()
        }
    }

    fn ended(reason: EndReason) -> Seen {
        Seen {
            connected: false,
            end: Some(reason),
            ends: 1,
            ..open()
        }
    }

    fn attempt(starts: u64) -> Seen {
        Seen {
            starts,
            ends: 1,
            ..Seen::default()
        }
    }

    fn why(link: &Link) -> (Cause, Option<Failure>) {
        let down = link.down().expect("the connection is down");
        (down.cause.clone(), down.failure.clone())
    }

    #[test]
    fn an_end_keeps_its_reason_through_attempts() {
        let mut link = Link::up(&open());
        assert_eq!(link.follow(&open(), false), Change::Same);
        assert_eq!(link.follow(&ended(EndReason::User), false), Change::Down);
        assert_eq!(why(&link), (Cause::User, None));

        // Cancelled: the text shown before.
        link.follow(&attempt(4), true);
        link.follow(&attempt(4), false);
        assert_eq!(why(&link), (Cause::User, None));

        link.failed("Refused.", &attempt(6));
        let failed = Seen {
            failed: true,
            ..attempt(6)
        };
        link.follow(&failed, false);
        let reason = |text: Option<&'static str>| {
            Some(Failure {
                reason: text.map(Into::into),
            })
        };
        assert_eq!(why(&link).1, reason(Some("Refused.")));
        // Cancelled after a failure: the failure again.
        link.follow(&attempt(8), false);
        assert_eq!(why(&link).1, reason(Some("Refused.")));

        // Another screen's attempt fails: its reason is not known here.
        let other = Seen {
            failed: true,
            ..attempt(10)
        };
        link.follow(&other, false);
        assert_eq!(why(&link).1, reason(None));

        let back = Seen {
            connected: true,
            ..attempt(12)
        };
        assert_eq!(link.follow(&back, false), Change::Back);
        assert!(link.down().is_none());
        assert_eq!(link.follow(&back, false), Change::Same);
    }

    #[test]
    fn an_own_attempt_tells_its_reason_itself() {
        let mut link = Link::up(&open());
        link.follow(&ended(EndReason::Lost), false);
        let failed = Seen {
            failed: true,
            ..attempt(4)
        };
        link.follow(&failed, true);
        assert_eq!(why(&link), (Cause::Lost, None));
    }

    #[test]
    fn a_lost_jump_host_is_named_when_it_is_known() {
        let mut seen = ended(EndReason::Jump);
        seen.jump = Some("bastion".into());
        let mut link = Link::up(&open());
        link.follow(&seen, false);
        assert_eq!(why(&link).0, Cause::Jump("bastion".into()));

        seen.jump = None;
        let mut link = Link::up(&open());
        link.follow(&seen, false);
        assert_eq!(why(&link).0, Cause::Lost);
    }

    #[test]
    fn an_attempt_on_the_open_connection_changes_nothing() {
        let mut link = Link::up(&open());
        let connecting = Seen {
            starts: 4,
            ..Seen::default()
        };
        assert_eq!(link.follow(&connecting, false), Change::Same);
        // Its variables are missing now, or it was cancelled: the connection is still open.
        let failed = Seen {
            failed: true,
            ..connecting
        };
        assert_eq!(link.follow(&failed, false), Change::Same);
    }

    #[test]
    fn an_end_and_a_reconnect_seen_at_once_list_again() {
        let mut link = Link::up(&open());
        let again = Seen {
            starts: 4,
            ends: 1,
            ..open()
        };
        assert_eq!(link.follow(&again, false), Change::Back);
        assert_eq!(link.follow(&again, false), Change::Same);
    }

    #[test]
    fn a_connection_that_ended_before_the_listing_is_down() {
        let seen = ended(EndReason::Lost);
        let mut link = Link::up(&seen);
        assert_eq!(link.follow(&seen, false), Change::Down);
    }

    #[test]
    fn a_call_that_finds_the_connection_gone_comes_before_its_end() {
        let mut link = Link::up(&open());
        link.lost(&open());
        assert_eq!(link.follow(&open(), false), Change::Down);
        assert_eq!(why(&link).0, Cause::Lost);
        link.follow(&ended(EndReason::User), false);
        assert_eq!(why(&link).0, Cause::User);
        let back = Seen {
            starts: 4,
            ends: 1,
            ..open()
        };
        assert_eq!(link.follow(&back, false), Change::Back);
    }
}
