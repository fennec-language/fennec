# Releases and who vouches for them

What the launcher installs is a release that the release keys have signed. CI builds a release, and a person signs it, offline, on a hardware key. The launcher builds in the public keys and trusts nothing else: not the release page, a mirror, a CDN, or TLS.

## What gets signed

A release is a **manifest**: its first line names what it is and its version, and then there's a line for each platform's archive, with the file's name, size and BLAKE3 hash.

```text
fennec toolchain 0.4.2
aarch64-apple-darwin fennec-v0.4.2-aarch64-apple-darwin.tar.gz 51234567 1f0c…
x86_64-unknown-linux-gnu fennec-v0.4.2-x86_64-unknown-linux-gnu.tar.gz 50999104 9ab4…
```

The release workflow writes it from the archives it built, as `fennec-v0.4.2.manifest` beside them, and publishes the release as a prerelease. It builds the launcher for each platform too, as `fennec-launcher-v0.4.2-<platform>.tar.gz` (`.zip` on Windows), whose one folder holds `fennec`, `fennec-setup` and `fennec-fetch`, and writes their manifest, `fennec-launcher-v0.4.2.manifest`, beside the toolchain's. Each night it installs both through the launcher's own code into an empty Fennec home, from a folder laid out as the bucket is and signed with keys made for the run, and uses them as a person would: `.github/scripts/release-dry-run.sh`. There's one way to write a manifest, so only that exact text reads as one. The launcher takes an archive only when its size and hash are the manifest's.

## Who signs

There are three release keys:

- two hardware keys (YubiKeys), whose Ed25519 key never leaves the device and signs only when it's touched and its PIN given;
- one key kept on paper, offline, for when a hardware key is lost.

| release | signatures it needs | namespace |
|---|---|---|
| a toolchain | 2 of the 3, from different keys | `fennec-toolchain` |
| the launcher | 2 of the 3, from different keys | `fennec-launcher` |

The launcher is what checks everything else, and a toolchain runs with its user's rights, so one stolen key can replace neither. Each kind is signed in its own namespace, so a toolchain's signature never counts for a launcher. **The 2-of-3 rule for the launcher is locked:** Chris decided it on 2026-11-08, along with CI never signing. It's one number in `crates/dist/src/lib.rs`. A toolchain needs 2 of 3 since 2026-12-02 (C3 of the Opus launcher audit, #2998), where it needed one.

## Making the keys, once

With OpenSSH 8.2 or later, built with FIDO support (Homebrew's `openssh` is; the copy macOS ships may not be):

```bash
ssh-keygen -t ed25519-sk -O verify-required -O application=ssh:fennec-release -C "fennec release, YubiKey 1" -f ~/.ssh/fennec_release_1
```

That's one for each YubiKey. The file it writes is only a handle: the key itself stays on the device. `-O verify-required` has it ask for its PIN as well as a touch, and say so in each signature: the launcher takes a hardware key's signature only when it says both, so a key made without it signs nothing the launcher takes. The paper key, on a machine that's never online:

```bash
ssh-keygen -t ed25519 -C "fennec release, paper" -f fennec_release_paper
```

Print the private key, then destroy the file. Each `.pub` file's line goes in `RELEASE_KEYS` in `crates/dist/src/lib.rs`, and in the same order between `release_keys='` and `'` in `site/public/install.sh` and between `$releaseKeys = @'` and `'@` in `site/public/install.ps1`: a test fails until all three say the same. Until that's done, nothing verifies, so nothing can be installed. Nobody but the person signing ever sees a private key: not CI, not this repository, and not an agent.

## Signing a release

1. Download `fennec-v0.4.2.manifest`, `fennec-launcher-v0.4.2.manifest` and `fennec-launcher-v0.4.2.SHA256SUMS` from the prerelease.
2. Check that the release's `Built twice, the same` job passed. CI builds each archive twice, from checkouts in two places on two machines, and that job holds that both builds made the same bytes, on every platform. One script builds them, `.github/scripts/release-build.sh`, with the environment in `release-env.sh`. On Linux they're built in containers pinned by digest, with their compilers pinned by version in `release-container.sh`, and every Ubuntu package by its SHA-256 in `.github/release-debs.lock`, fetched from Launchpad, which keeps every version (`.github/scripts/release-debs.sh` writes it, and a bump is that one command and a review of the diff), so the same commit builds the same bytes off GitHub too: no path of the machine's, and no time but the commit's, goes in what's built.
3. Build it again yourself, off GitHub, and sign only if it says every archive is the same:

   ```bash
   .github/scripts/rebuild-release.sh v0.4.2 fennec-v0.4.2.manifest fennec-launcher-v0.4.2.manifest
   ```

   It clones the tag afresh and builds this machine's Linux archives, musl runtime and all, in the containers and with the compilers the tag pins. Each archive's size and BLAKE3 hash has to be the manifest's line for it. It exits 0 only when every archive is; otherwise it names each one that isn't, says not to sign, and keeps its build to look at. It needs git and Docker: on a Mac with Colima, run it with `REBUILD_DOCKER="docker --context <yours>"`. See [what the rebuild checks](#what-the-rebuild-checks).
4. Sign it, touching the key when it blinks:

   ```bash
   ssh-keygen -Y sign -f ~/.ssh/fennec_release_1 -n fennec-toolchain fennec-v0.4.2.manifest
   ```

5. Check it before uploading, with `fennec-dist`, which this repository builds:

   ```bash
   fennec-dist verify toolchain fennec-v0.4.2.manifest fennec-v0.4.2.manifest.sig
   ```

6. Upload `fennec-v0.4.2.manifest.sig` to the release, and mark it a release.

A launcher release is signed the same way in the `fennec-launcher` namespace, by two of the keys. The two signatures go one after the other in one `.sig` file.

So is its `fennec-launcher-v0.4.2.SHA256SUMS`, by the same two keys, in the same namespace, into `fennec-launcher-v0.4.2.SHA256SUMS.sig`. The launcher checks everything else, but the first launcher a person installs comes through `install.sh` or `install.ps1`, which check what they download against those sums. The manifest's BLAKE3 hashes are no help there, since no stock tool checks them, so the sums are signed too, and the scripts check the signatures with OpenSSH's `ssh-keygen -Y verify`, against the keys written into them. A test holds those keys the same as `RELEASE_KEYS`, so a key added there goes into both scripts too. Before uploading, check it as the scripts will:

```bash
printf 'k1 namespaces="fennec-launcher" %s\n' "$(cat ~/.ssh/fennec_release_1.pub)" > allowed_signers
ssh-keygen -Y verify -f allowed_signers -I k1 -n fennec-launcher -s one.sig < fennec-launcher-v0.4.2.SHA256SUMS
```

with each signature in a file of its own, `one.sig` here, and each key's line in `allowed_signers`. Upload both `.sig` files to the release. `ssh-keygen -Y verify` has no way to ask whether a hardware key's PIN was given, as the launcher asks, so the scripts take a hardware key's signature with a touch alone; they still need two keys.

### Which is newest

Which release is newest is what two of the keys say, in a file `newest`, not the release page or the bucket:

```text
fennec newest 7
expires 2027-06-01
toolchain 0.4.2
launcher 0.4.2
withdrawn 0.3.0
```

At each release, write one numbered one above the last, naming the new toolchain and launcher, with any release withdrawn, and sign it in its own namespace by two of the keys, one signature after the other in one `.sig`:

```bash
fennec-dist newest 8 0.4.2 0.4.2 0.3.0 > newest
ssh-keygen -Y sign -f ~/.ssh/fennec_release_1 -n fennec-newest newest
fennec-dist verify newest newest newest.sig
```

Upload `newest` and `newest.sig` to the release. `fennec toolchain install --latest`, `fennec update --latest` and `fennec --latest` read the latest release's, and the upload below puts them in the bucket, where `fennec self update` and the install scripts read them.

- **Its number only rises.** A launcher keeps the last `newest` it read and refuses one numbered lower, so a mirror can't hand back an older one.
- **It's good for 180 days** from the day `fennec-dist newest` writes it. Past that, the commands that ask what's newest refuse it, so a mirror can't keep handing over the last one it had. What's installed runs as it is. With no release in 180 days, sign the same again, numbered one higher, replace it on the latest release, and run the upload again on that release's tag.
- **A release withdrawn**, for a fault found in it, is named on a `withdrawn` line. Signed in a `newest` numbered higher, it isn't installed, run or pinned anywhere once a launcher has read that file, and `fennec toolchain list` marks it.
- **A key known to be stolen is revoked** on a `revoked` line holding its public key: `fennec-dist newest ... --revoked <its .pub file>`. Signed by two of the other keys, in a `newest` numbered higher, it counts for nothing once a launcher has read that file: not for a toolchain, a launcher or the next `newest`. A launcher trusts the keys built into it for good, so this is how one stops counting. Releases it signed then need signing again by the keys left.
- **The release workflow checks each night** that the `newest` in the bucket is good for more than 30 days, and fails saying so when it isn't (`.github/scripts/newest-expiry.sh`). That's the reminder to sign a new one.

### Putting the launcher up

Toolchains are fetched from the GitHub release. The launcher is fetched from the bucket `fennec-dl`, served at `https://dl.fennec-lang.dev`. Once `fennec-launcher-v0.4.2.manifest.sig` and `fennec-launcher-v0.4.2.SHA256SUMS.sig` are on the release, start the release workflow by hand on the tag:

```bash
gh workflow run release.yml --ref v0.4.2
```

It builds the tag again, and its `upload` job waits for Chris to approve the `release` environment, which holds the bucket's token. Before anything else, it lists the bucket, writing nothing, so a wrong token fails there. Then it uploads only when all of these hold, and otherwise fails saying which one didn't:
- the release has the `.sig`;
- the release keys built into `fennec-dist` signed the manifest as the launcher needs;
- the manifest is the one this run built, byte for byte;
- the release has the `SHA256SUMS` and its `.sig`, the sums are the archives this run built, and two of the keys written into `install.sh` signed them, checked as the install scripts check them;
- the release has `newest` and its `.sig`, naming this launcher, numbered no lower than the bucket's, and signed as the launcher and the install scripts each check it;
- the run's own `Built twice, the same` check and dry run passed.

The archives it uploads are the ones that run built, kept 14 days for this, so approve it within 14 days. After that, the upload fails for want of them, uploading nothing, and a new run on the tag builds them again.

It puts the archives, their `SHA256SUMS` and its `.sig`, the manifest and its `.sig` under `launcher/v0.4.2/`, never replacing a file already there with other bytes. It puts `newest` and its `.sig` up last, never naming an older launcher than the bucket's. Then it reads `newest` and the manifest back from `https://dl.fennec-lang.dev`. Until there are release keys, nothing can verify, so it uploads nothing. The script is `.github/scripts/release-upload.sh`.

### What the rebuild checks

The rebuild is what shows a release is its tag's source and nothing else, since it doesn't run on GitHub's machines. It builds what the signing machine runs without emulation:

| archive | checked by |
|---|---|
| Arm Linux (`aarch64-unknown-linux-gnu`) | the signer's rebuild, from a Mac or an Arm Linux machine |
| x86-64 Linux (`x86_64-unknown-linux-gnu`) | the signer's rebuild from an x86-64 Linux machine; from a Mac, CI's `Built twice, the same` check only |
| Arm Mac (`aarch64-apple-darwin`) | the signer's rebuild, from an Arm Mac with the Xcode the release pins; without it, CI's `Built twice, the same` check only |
| Intel Mac (`x86_64-apple-darwin`) | CI's `Built twice, the same` check only |
| Windows (`x86_64-pc-windows-gnullvm`) | CI's `Built twice, the same` check only |

CI's check builds each archive twice on two of GitHub's machines, so it shows a build doesn't depend on where it ran, but not that GitHub built from the tag.

Each Mac archive is built with one Xcode, named by its build number in `.github/scripts/release-env.sh`: 27.2 (27B52) for the Arm Mac, the signing Mac's own, and 26.3 (17C529) for the Intel Mac. Xcode's linker lays out a program differently from one version to the next, and GitHub's default Xcode moves between runs, so a build without its pinned Xcode stops rather than use another. **When the signing Mac's Xcode updates, the pin is moved first, in a pull request, and the rebuild has to match before the next signing,** so the two never drift apart unseen.

`fennec self update` installs a launcher release. It reads `newest`, which names the newest launcher, then `v<version>/fennec-launcher-v<version>.manifest`, its `.sig` and the archive for its platform, from `https://dl.fennec-lang.dev/launcher` or `FENNEC_LAUNCHER_DIST`. The archive's one top folder, `fennec-launcher-v<version>-<platform>`, holds the launcher's three programs: `fennec`, `fennec-setup` and `fennec-fetch`. It replaces only the launcher installed as `~/.fennec/bin/fennec`, only with a newer version, and only one two of the keys signed. Until there are keys, it refuses before fetching anything.
