# Flathub submission

Everything for the first submission to `flathub/flathub`. Do it once; after that
`scripts/ci/update_flathub.nu` (the release workflow) keeps the app repo current.

## Order

1. Cut the release: `just release X.Y.Z`. The tag must exist, because the manifest and the
   metainfo screenshots point at `vX.Y.Z`.
2. Fork `flathub/flathub`, branch off `new-pr`, add a folder named after the app id with:
   - `io.github.sorinirimies.CleanSys.yml` (this directory's manifest, with the real commit:
     `git rev-parse vX.Y.Z^{commit}`)
   - `cargo-sources.json` (`python3 flatpak-cargo-generator.py Cargo.lock -o cargo-sources.json`,
     from `flatpak-builder-tools/cargo`)
3. Open the PR against `new-pr` with the text below.
4. After it is accepted, Flathub creates `flathub/io.github.sorinirimies.CleanSys`; give the
   release workflow push access via the `FLATHUB_TOKEN` secret.

## PR text

> Add io.github.sorinirimies.CleanSys
>
> CleanSys is a system cleaner written in Rust (iced). It scans for caches, build output and
> other disk hogs, shows how much each cleaner can free, and deletes only after a confirmation.
>
> A few things you may want to ask about:
>
> - `--filesystem=home`: the whole job is to measure and remove caches under the home folder,
>   hidden ones included (`~/.cache`, `~/.npm`, `~/.cargo`, browser profiles). I could not find
>   a narrower permission that works.
> - No network access: it never talks to the internet.
>
> I am the upstream author. It builds offline from `cargo-sources.json`.

## Not verified here

Written on macOS, where `flatpak-builder` does not run: the Flatpak has never been built. Build it once on Linux
before opening the PR:

    flatpak-builder --user --install --force-clean build packaging/flatpak/io.github.sorinirimies.CleanSys.yml
