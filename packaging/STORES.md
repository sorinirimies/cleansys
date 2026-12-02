# Where CleanSys is published

Every release (`just bump X.Y.Z`, then the tag push) runs `.github/workflows/release.yml`.
A store job whose secret is missing is skipped, so the release itself never fails on it.

| Channel | OS | What it ships | Job | Needs |
|---|---|---|---|---|
| GitHub release | all | tarballs/zips of the three binaries, `.deb`, `.rpm`, AppImage, universal DMG, Windows installer | `publish` | nothing |
| crates.io | all | `cargo install cleansys` / `cleansys-gui` / `cleansys-web` | `crates-io` | `CRATES_IO_TOKEN` |
| apt repository (GitHub Pages) | Debian, Ubuntu, Pop!_OS, Mint | the three `.deb`s, amd64 and arm64, signed | `apt.yml` (after `Release`) | `APT_SIGNING_KEY`, Pages set to "GitHub Actions" |
| Snap Store | Linux | `cleansys` (TUI + CLI), `cleansys-web`; both classic | `publish-snap` | `SNAPCRAFT_STORE_CREDENTIALS`, classic approval |
| Flathub (and so COSMIC Store, GNOME Software, KDE Discover) | Linux | the GUI | `update-flathub` | first submission, then `FLATHUB_TOKEN` |
| AUR `cleansys` | Arch | built from the source tarball | `aur` | `AUR_USERNAME`, `AUR_EMAIL`, `AUR_SSH_PRIVATE_KEY` |
| AUR `cleansys-bin` | Arch | the release `.deb`s unpacked, no compiling | `aur` | same |
| Homebrew tap | macOS, Linux | cask `cleansys` (the app), formulae `cleansys`, `cleansys-web` | `homebrew` | `TAP_GITHUB_TOKEN` |
| Scoop bucket | Windows | all three `.exe`s, Start-menu shortcut for the GUI | `scoop` | `TAP_GITHUB_TOKEN` |
| winget | Windows | the installer | `winget` | first submission, then `WINGET_TOKEN` |

Generators: `scripts/ci/stores.nu` (Homebrew, Scoop, `cleansys-bin`), `scripts/ci/package_desktop.nu aur`
(`cleansys`), `scripts/ci/update_flathub.nu`, `scripts/ci/snap_prepare.nu`. Tests: `scripts/tests/`.
Try them on a real release: `gh release download vX.Y.Z -D /tmp/rel`, then
`nu scripts/ci/stores.nu manifests X.Y.Z --dist /tmp/rel --out /tmp/manifests`.

## One-time steps (the owner's accounts)

**apt repository.** Make the signing key once and keep the file somewhere safe (a password
manager): it is the only copy, and losing it means every user has to fetch a new key.

    nu scripts/ci/apt_repo.nu key --out ~/cleansys-apt-signing-key.asc
    gh secret set APT_SIGNING_KEY -R sorinirimies/cleansys < ~/cleansys-apt-signing-key.asc

Then run the `Apt repository` workflow once (`gh workflow run apt.yml`); later releases trigger it.

**Homebrew and Scoop.** The repos `sorinirimies/homebrew-tap` and `sorinirimies/scoop-bucket` exist
(nuance uses them). Create a fine-grained token: only those two repositories, *Contents: read and
write*. Save it as `TAP_GITHUB_TOKEN` in cleansys (the same name gitkraft and nuance use):

    gh secret set TAP_GITHUB_TOKEN -R sorinirimies/cleansys

**AUR.** Make an account on aur.archlinux.org and add an SSH public key to it (a key only for this).
The package names `cleansys` and `cleansys-bin` are free; the first push creates them. Then:

    gh secret set AUR_USERNAME -R sorinirimies/cleansys
    gh secret set AUR_EMAIL -R sorinirimies/cleansys
    gh secret set AUR_SSH_PRIVATE_KEY -R sorinirimies/cleansys < ~/.ssh/aur

**winget.** Fork `microsoft/winget-pkgs` to your account. Submit the first version by hand with
[komac](https://github.com/russellbanks/Komac) after a release (it reads the installer, an NSIS
per-machine install with `/S` for silent):

    komac new SorinIrimies.CleanSys --version X.Y.Z \
      --urls https://github.com/sorinirimies/cleansys/releases/download/vX.Y.Z/cleansys-X.Y.Z-windows-x86_64-setup.exe \
      --submit

Once Microsoft merges it, create a classic token with `public_repo` and save it as `WINGET_TOKEN`;
later versions are opened as pull requests by the `winget` job.

**Snap Store.** Register the names `cleansys` and `cleansys-web` on snapcraft.io, then
`snapcraft export-login --snaps cleansys,cleansys-web --channels stable -` into the secret
`SNAPCRAFT_STORE_CREDENTIALS`. Both snaps are `confinement: classic`, because a cleaner must read
and delete hidden cache folders all over the home folder, which the strict `home` plug forbids. The
store reviews classic by hand: ask once for each name in the "store-requests" category at
forum.snapcraft.io (reason: a system cleaner); until it is granted the publish job fails.

**Flathub.** See `flatpak/SUBMISSION.md` (fork `flathub/flathub`, PR against `new-pr`, then
`FLATHUB_TOKEN`). Build it once on Linux before the PR; it has never been built. The sandbox grants `--filesystem=home`, so
  system (root) cleaners are out of reach there.

## Known limits

- **macOS Gatekeeper.** The app is signed ad hoc, not notarized (by choice: no paid Apple
  account, no Mac App Store), so a downloaded copy is refused until
  `xattr -dr com.apple.quarantine /Applications/CleanSys.app`; the cask says so.
- **Windows.** No Microsoft Store (by choice); winget and Scoop take the unsigned installer, though
  SmartScreen may warn on first run.
- **Homebrew on Linux** uses the glibc-linked tarballs built on `ubuntu-latest`, so it needs a
  distro with that glibc or newer.
- **Homebrew trust.** Recent Homebrew versions require third-party taps to be trusted once:
  `brew trust --tap sorinirimies/tap`.
