//! Which release is newest, as the release keys say it, in place of a mirror's `latest` or where
//! GitHub's page redirects. It's a file, `newest`, signed in its own namespace by as many of the
//! keys as a launcher release, since it can hold every launcher back:
//!
//! ```text
//! fennec newest 7
//! expires 2027-06-01
//! toolchain 0.4.2
//! launcher 0.4.2
//! withdrawn 0.3.0
//! revoked ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA... fennec release, YubiKey 2
//! ```
//!
//! Its number only goes up: a launcher remembers the highest it's seen and refuses one below it, so
//! a mirror can't hand back an older file, naming an older release, once a newer one was read. It
//! expires, 180 days after it's signed, so a mirror can't keep serving the last one it had for
//! ever either: the signer signs a new one at each release, or at least that often. A release
//! withdrawn, for a hole found in it, is named, and refused. A release key known to be stolen is
//! revoked: a launcher built to trust it counts its signatures for nothing once it has read the
//! `newest` that says so, this one's own among them. A line it doesn't know, which a later launcher
//! may, is skipped, as it's signed like the rest.

use std::fmt::Write as _;

use crate::PublicKey;

/// The namespace `newest` is signed in.
pub const NAMESPACE: &str = "fennec-newest";

/// How many of the release keys have to sign it: as many as a launcher release.
pub const NEEDS: usize = 2;

/// How long a `newest` is good for once it's signed.
pub const GOOD_FOR_DAYS: i64 = 180;

/// A day, counted from 1970-01-01, written as `2027-06-01`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(i64);

impl Day {
    /// Today, in UTC.
    #[must_use]
    pub fn today() -> Day {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        Day(i64::try_from(seconds / 86_400).unwrap_or(i64::MAX))
    }

    /// The day `days` after this one.
    #[must_use]
    pub fn after(self, days: i64) -> Day {
        Day(self.0.saturating_add(days))
    }

    /// The day `text` writes, as `2027-06-01`, if it's one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Day> {
        let [year, month, day] = text.split('-').collect::<Vec<_>>()[..] else { return None };
        let digits =
            |part: &str, width: usize| part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit());
        if !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
            return None;
        }
        let (year, month, day) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
        let counted = Day(days_from_civil(year, month, day));
        // A day past its month's end, like 2027-02-30, isn't one.
        (counted.civil() == (year, month, day)).then_some(counted)
    }

    /// Its year, month and day.
    fn civil(self) -> (i64, u32, u32) {
        let days = self.0 + 719_468;
        let era = days.div_euclid(146_097);
        let of_era = days - era * 146_097;
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        (year, u32::try_from(month).unwrap_or(0), u32::try_from(day).unwrap_or(0))
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (year, month, day) = self.civil();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

/// The days from 1970-01-01 to a day of the Gregorian calendar.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted = (i64::from(month) + 9) % 12;
    let of_year = (153 * shifted + 2) / 5 + i64::from(day) - 1;
    let of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year;
    era * 146_097 + of_era - 719_468
}

/// What `newest` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest {
    /// Its number, which only goes up from one signed `newest` to the next.
    pub number: u64,
    /// The last day it's good for.
    pub expires: Day,
    /// The newest toolchain.
    pub toolchain: String,
    /// The newest launcher.
    pub launcher: String,
    /// The releases withdrawn, which are never installed, run or pinned.
    pub withdrawn: Vec<String>,
    /// The release keys revoked, as OpenSSH public key lines, whose signatures count for nothing.
    pub revoked: Vec<String>,
}

impl Newest {
    /// What `text` says, if it's a `newest`.
    ///
    /// # Errors
    ///
    /// When it isn't one: its first line isn't `fennec newest <number>`, or it hasn't each of
    /// `expires`, `toolchain` and `launcher` once, each a day or a version.
    pub fn parse(text: &str) -> Result<Newest, String> {
        let mut lines = text.lines();
        let first = lines.next().ok_or("`newest` is empty")?;
        let number = first
            .strip_prefix("fennec newest ")
            .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|number| number.parse().ok())
            .ok_or_else(|| format!("`newest` starts `{first}`, not `fennec newest <number>`"))?;
        let (mut expires, mut toolchain, mut launcher) = (None, None, None);
        let (mut withdrawn, mut revoked) = (Vec::new(), Vec::new());
        for line in lines {
            let (what, said) = line.split_once(' ').unwrap_or((line, ""));
            let version = || {
                (crate::plain(said, "+") && said.starts_with(|first: char| first.is_ascii_digit()))
                    .then(|| said.to_owned())
                    .ok_or_else(|| format!("`newest`'s `{line}` doesn't name a version"))
            };
            let once = |seen: bool| if seen { Err(format!("`newest` says `{what}` twice")) } else { Ok(()) };
            match what {
                "expires" => {
                    once(expires.is_some())?;
                    expires =
                        Some(Day::parse(said).ok_or_else(|| format!("`newest`'s `{line}` isn't a day"))?);
                }
                "toolchain" => {
                    once(toolchain.is_some())?;
                    toolchain = Some(version()?);
                }
                "launcher" => {
                    once(launcher.is_some())?;
                    launcher = Some(version()?);
                }
                "withdrawn" => withdrawn.push(version()?),
                "revoked" => {
                    PublicKey::parse(said).map_err(|why| format!("`newest`'s `revoked` line: {why}"))?;
                    revoked.push(said.to_owned());
                }
                // A line a later launcher knows, signed with the rest.
                _ => {}
            }
        }
        let missing = |what: &str| format!("`newest` says no `{what}`");
        Ok(Newest {
            number,
            expires: expires.ok_or_else(|| missing("expires"))?,
            toolchain: toolchain.ok_or_else(|| missing("toolchain"))?,
            launcher: launcher.ok_or_else(|| missing("launcher"))?,
            withdrawn,
            revoked,
        })
    }

    /// Its text, as it's signed.
    #[must_use]
    pub fn write(&self) -> String {
        let mut text = format!(
            "fennec newest {}\nexpires {}\ntoolchain {}\nlauncher {}\n",
            self.number, self.expires, self.toolchain, self.launcher
        );
        for version in &self.withdrawn {
            let _ = writeln!(text, "withdrawn {version}");
        }
        for key in &self.revoked {
            let _ = writeln!(text, "revoked {key}");
        }
        text
    }

    /// The keys it revokes.
    #[must_use]
    pub fn revoked_keys(&self) -> Vec<PublicKey> {
        // Each was read as a key, so each parses.
        self.revoked.iter().filter_map(|line| PublicKey::parse(line).ok()).collect()
    }

    /// `trusted`, but for the keys it revokes.
    #[must_use]
    pub fn still_trusted(&self, trusted: &[PublicKey]) -> Vec<PublicKey> {
        let revoked = self.revoked_keys();
        trusted.iter().filter(|key| !revoked.contains(key)).cloned().collect()
    }

    /// Whether the release `version` is withdrawn.
    #[must_use]
    pub fn withdraws(&self, version: &str) -> bool {
        self.withdrawn.iter().any(|withdrawn| withdrawn == version)
    }

    /// Whether it's past the day it's good for, on `today`.
    #[must_use]
    pub fn expired(&self, today: Day) -> bool {
        today > self.expires
    }
}

/// The `newest` `text`, if enough of `trusted` signed it, in `signatures`: what `ssh-keygen -Y
/// sign -n fennec-newest` wrote for each key, one after another.
///
/// # Errors
///
/// When it isn't signed by enough of `trusted`, or isn't a `newest`.
///
/// A key it revokes doesn't count for it: one stolen can't vouch for the file that revokes it.
pub fn verified_by(text: &[u8], signatures: &str, trusted: &[PublicKey]) -> Result<Newest, String> {
    let newest = Newest::parse(std::str::from_utf8(text).map_err(|_| "`newest` isn't text")?)?;
    let trusted = newest.still_trusted(trusted);
    let vouching = crate::vouching(signatures, NAMESPACE, text, &trusted)?;
    if vouching < NEEDS {
        let keys = if trusted.len() == 1 { "key" } else { "keys" };
        return Err(format!(
            "`newest` is signed by {vouching} of the {} {keys} this build of Fennec trusts, and it needs {NEEDS}",
            trusted.len()
        ));
    }
    Ok(newest)
}

#[cfg(test)]
mod tests {
    use super::{Day, Newest};

    #[test]
    fn a_day_is_written_and_read_as_the_calendar_has_it() {
        for (text, days) in
            [("1970-01-01", 0), ("2000-02-29", 11_016), ("2026-12-02", 20_789), ("2027-06-01", 20_970)]
        {
            let day = Day::parse(text).unwrap();
            assert_eq!((day.0, day.to_string()), (days, text.to_owned()));
        }
        for wrong in ["2027-02-29", "2027-13-01", "2027-6-01", "27-06-01", "2027-06-01x", ""] {
            assert_eq!(Day::parse(wrong), None, "{wrong}");
        }
        assert_eq!(Day::parse("2026-12-02").unwrap().after(180).to_string(), "2027-05-31");
    }

    #[test]
    fn newest_is_read_as_it_is_written_and_skips_what_it_doesnt_know() {
        let text = "fennec newest 7\nexpires 2027-06-01\ntoolchain 0.4.2\nlauncher 0.4.1\nwithdrawn 0.3.0\nwithdrawn 0.4.0\n";
        let newest = Newest::parse(text).unwrap();
        assert_eq!(newest.write(), text);
        assert!(newest.withdraws("0.3.0") && !newest.withdraws("0.4.2"));
        assert!(!newest.expired(Day::parse("2027-06-01").unwrap()));
        assert!(newest.expired(Day::parse("2027-06-02").unwrap()));
        let revoking = format!(
            "{text}revoked ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl one stolen\n"
        );
        let revokes = Newest::parse(&revoking).unwrap();
        assert_eq!((revokes.write(), revokes.revoked_keys().len()), (revoking.clone(), 1));
        let not_a_key = format!("{text}revoked ssh-rsa AAAA nope\n");
        assert!(Newest::parse(&not_a_key).unwrap_err().contains("`revoked` line"), "{not_a_key}");
        let later = format!("{text}mirror-note something a later launcher reads\n");
        assert_eq!(Newest::parse(&later).unwrap(), newest);
        for (wrong, said) in [
            ("", "is empty"),
            ("fennec newest -1\n", "not `fennec newest <number>`"),
            ("fennec newest 7\ntoolchain 0.4.2\nlauncher 0.4.2\n", "says no `expires`"),
            ("fennec newest 7\nexpires 2027-06-01\nlauncher 0.4.2\n", "says no `toolchain`"),
            (
                "fennec newest 7\nexpires 2027-06-01\ntoolchain 0.4.2\ntoolchain 0.4.3\nlauncher 0.4.2\n",
                "twice",
            ),
            ("fennec newest 7\nexpires soon\ntoolchain 0.4.2\nlauncher 0.4.2\n", "isn't a day"),
            (
                "fennec newest 7\nexpires 2027-06-01\ntoolchain ../x\nlauncher 0.4.2\n",
                "doesn't name a version",
            ),
        ] {
            let refused = Newest::parse(wrong).unwrap_err();
            assert!(refused.contains(said), "{wrong:?}: {refused}");
        }
    }
}
