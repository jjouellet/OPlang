#!/bin/bash
# Says which tests a change needs, for .github/workflows/tests.yml, and for the previews of release.yml.
# Usage: needed.sh, in a checkout that has the commit before this one too
set -eu
new='debian:13' # with every change
others='debian:12 ubuntu:22.04 ubuntu:24.04 ubuntu:26.04 almalinux:9 almalinux:10 rockylinux/rockylinux:9 rockylinux/rockylinux:10
  quay.io/centos/centos:stream9 quay.io/centos/centos:stream10 fedora:43 fedora:45'
# In virtual machines. Containers have no SELinux, which can forbid what `deploy` does.
watched=('almalinux:9 and SELinux' 'almalinux:10 and SELinux' 'fedora:45 and SELinux')
list() { printf '"%s",' "$@" | sed 's/^/systems=[/; s/,$/]\n/'; }
# Once a week, and when someone asks for it: everything.
if [ "${GITHUB_EVENT_NAME:-}" != pull_request ]; then echo code=true; echo mac=true; list $new $others "${watched[@]}"; exit; fi
# What GitHub checks out is the change as it would be merged. The first parent is where it goes.
# For a preview, SINCE is the newest one that is out: a merge in between can have got none.
changed=$(git diff --name-only "${SINCE:-HEAD^1}" HEAD)
# These are only texts. GUIDE.md, BEST_PRACTICES.md and MIGRATING.md are not, because the compiler has them inside, and neither is SERVER.md, because two tests read it. The licenses are in the compiler too.
if ! grep -qvE '^(AGENTS|CLAUDE|CONTRIBUTING|README|SECURITY|SPEC|THREAT_MODEL|TODO)\.md$|^\.github/(ISSUE_TEMPLATE/|.*\.md$)|^bench/ai/README\.md$' <<<"$changed"; then
  echo code=false; echo mac=false; list $new; exit
fi
echo code=true
# What can be different on a Mac: the scripts, what is in the one file, and how Docker gets it.
if grep -qE '^(deploy/|tool/|install\.sh$|oplang$|Dockerfile$|\.dockerignore$|compiler/(src/alone\.rs|Cargo\.(toml|lock))$|tests/(apart|apple)\.sh$|\.github/(needed\.sh|mac\.sh|workflows/tests\.yml)$)' <<<"$changed"; then echo mac=true; else echo mac=false; fi
# What runs on a server, and what tests that.
if grep -qE '^(deploy/|tool/|install\.sh$|oplang$|test$|Dockerfile$|tests/(deploy\.|server/|client\.py)|\.github/(needed\.sh|workflows/))' <<<"$changed"; then list $new $others "${watched[@]}"; else list $new; fi
