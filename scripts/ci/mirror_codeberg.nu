#!/usr/bin/env nu
# ── CleanSys · mirror_codeberg.nu ───────────────────────────────────
# Push the default branch (fast-forward only) and the tags (forced: a tag moved on GitHub
# must move on the mirror too) to the read-only Codeberg mirror. Called by .github/workflows/mirror-codeberg.yml. Without CODEBERG_TOKEN it only
# prints a notice.
# ────────────────────────────────────────────────────────────────────

def main [] {
    let token = ($env.CODEBERG_TOKEN? | default "")
    if ($token | is-empty) {
        print "::notice::CODEBERG_TOKEN is not set: nothing mirrored"
        return
    }
    let user = ($env.CODEBERG_USER? | default "sorinirimies")
    let branch = $env.BRANCH
    let basic = ($"($user):($token)" | encode base64)
    print $"::add-mask::($basic)"
    $env.GIT_LFS_SKIP_PUSH = "1"
    let url = $"https://codeberg.org/($env.GITHUB_REPOSITORY).git"
    let header = $"http.extraheader=Authorization: Basic ($basic)"
    ^git -c $header push $url $"refs/remotes/origin/($branch):refs/heads/($branch)"
    ^git -c $header push $url "+refs/tags/*:refs/tags/*"
}
