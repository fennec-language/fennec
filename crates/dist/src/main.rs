//! `fennec-dist`, for making releases rather than using them:
//!
//! ```text
//! fennec-dist manifest <toolchain|launcher> <version> <archive>...
//! fennec-dist verify <toolchain|launcher> <manifest> <signatures> [<public keys>]
//! fennec-dist newest <number> <toolchain version> <launcher version> [<withdrawn version>...] [--revoked <public keys>]
//! fennec-dist verify newest <newest> <signatures> [<public keys>]
//! ```
//!
//! `manifest` writes a release's manifest, from the archives CI built, to standard output. That's
//! what gets signed, offline: `ssh-keygen -Y sign -f <key> -n fennec-toolchain <manifest>`.
//! `verify` says whether a manifest has the signatures it needs, from the keys built in, or from a
//! file of OpenSSH public keys, one a line, to try keys that aren't built in yet. `newest` writes
//! the file that says which release is newest (`fennec_dist::newest`), good for 180 days from
//! today, to be signed in the `fennec-newest` namespace by two of the keys, and `verify newest`
//! checks it as the launcher will.

#![expect(clippy::print_stdout, reason = "the command prints a manifest or a verdict")]
#![expect(clippy::print_stderr, reason = "and says why it couldn't")]

use std::process::ExitCode;

use fennec_dist::newest::{Day, Newest};
use fennec_dist::{Kind, Manifest, PublicKey};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["manifest", kind, version, archives @ ..] if !archives.is_empty() => {
            manifest(kind, version, archives)
        }
        ["newest", number, toolchain, launcher, withdrawn @ ..] => newest(number, toolchain, launcher, withdrawn),
        ["verify", "newest", newest, signatures] => verify_newest(newest, signatures, None),
        ["verify", "newest", newest, signatures, keys] => verify_newest(newest, signatures, Some(keys)),
        ["verify", kind, manifest, signatures] => verify(kind, manifest, signatures, None),
        ["verify", kind, manifest, signatures, keys] => verify(kind, manifest, signatures, Some(keys)),
        _ => Err("usage: fennec-dist manifest <toolchain|launcher> <version> <archive>...\n       \
                  fennec-dist verify <toolchain|launcher|newest> <manifest> <signatures> [<public keys>]\n       \
                  fennec-dist newest <number> <toolchain version> <launcher version> [<withdrawn version>...] [--revoked <public keys>]"
            .to_owned()),
    };
    match done {
        Ok(said) => {
            print!("{said}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("error: {why}");
            ExitCode::FAILURE
        }
    }
}

fn kind(word: &str) -> Result<Kind, String> {
    Kind::named(word).ok_or_else(|| format!("`{word}` isn't `toolchain` or `launcher`"))
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|err| format!("couldn't read {path}: {err}"))
}

fn manifest(kind_word: &str, version: &str, archives: &[&str]) -> Result<String, String> {
    let mut read_in = Vec::new();
    for path in archives {
        let name = std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{path} has no file name"))?;
        read_in.push((name, read(path)?));
    }
    Ok(Manifest::of_archives(kind(kind_word)?, version, &read_in)?.write())
}

/// The keys in the file `keys`, one a line, or else the ones built in.
fn trusted(keys: Option<&str>) -> Result<Vec<PublicKey>, String> {
    match keys {
        Some(keys) => {
            let keys = String::from_utf8(read(keys)?).map_err(|_| "the keys aren't text".to_owned())?;
            keys.lines().filter(|line| !line.trim().is_empty()).map(PublicKey::parse).collect()
        }
        None => fennec_dist::release_keys(),
    }
}

/// The text of a `newest` numbered `number`, naming the newest toolchain and launcher and the
/// releases withdrawn, good for `GOOD_FOR_DAYS` from today. `--revoked` and a file of OpenSSH
/// public keys, one a line, among the rest, revokes those keys.
fn newest(number: &str, toolchain: &str, launcher: &str, rest: &[&str]) -> Result<String, String> {
    let number = number.parse().map_err(|_| format!("`{number}` isn't a number"))?;
    let (mut withdrawn, mut revoked) = (Vec::new(), Vec::new());
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if *word == "--revoked" {
            let file = words.next().ok_or("`--revoked` names no file of public keys")?;
            let keys = String::from_utf8(read(file)?).map_err(|_| "the keys aren't text".to_owned())?;
            revoked.extend(keys.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned));
        } else {
            withdrawn.push((*word).to_owned());
        }
    }
    let newest = Newest {
        number,
        expires: Day::today().after(fennec_dist::newest::GOOD_FOR_DAYS),
        toolchain: toolchain.to_owned(),
        launcher: launcher.to_owned(),
        withdrawn,
        revoked,
    };
    // What's written reads back as itself, so each version and key given is one.
    let text = newest.write();
    Newest::parse(&text)?;
    Ok(text)
}

fn verify_newest(newest: &str, signatures: &str, keys: Option<&str>) -> Result<String, String> {
    let text = read(newest)?;
    let signatures =
        String::from_utf8(read(signatures)?).map_err(|_| "the signatures aren't text".to_owned())?;
    let newest = fennec_dist::newest::verified_by(&text, &signatures, &trusted(keys)?)?;
    Ok(format!("fennec newest {}: signed as it needs to be, good until {}\n", newest.number, newest.expires))
}

fn verify(kind_word: &str, manifest: &str, signatures: &str, keys: Option<&str>) -> Result<String, String> {
    let kind = kind(kind_word)?;
    let text = read(manifest)?;
    let signatures =
        String::from_utf8(read(signatures)?).map_err(|_| "the signatures aren't text".to_owned())?;
    let trusted = trusted(keys)?;
    let release = fennec_dist::verified_by(&text, &signatures, kind, &trusted)?;
    Ok(format!("fennec {} {}: signed as it needs to be\n", kind_word, release.version))
}
