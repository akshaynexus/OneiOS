# Review forks and backport changes

An audit ends with a list of candidates. Apply, push, merge or release changes only when
requested. Follow [project rules](../CLAUDE.md) and compare with the [previous survey](forks.md).

## Collect candidates

Start at the repository root with an authenticated GitHub CLI and `jq`. Use the date of
the previous survey in UTC. The commands below collect public metadata in ignored output.

```bash
P=out/fork-pass/$(date -u +%F)
mkdir -p "$P"
: "${LAST:?Set LAST to the previous survey timestamp in UTC}"
```

### Direct forks and depth-2 subforks

```bash
for root in akshaynexus/OneiOS akshaynexus/OneOS; do
  gh api "repos/$root/forks?per_page=100" --paginate \
    --jq '.[] | [.full_name, .pushed_at, .default_branch, .parent.full_name // "", (.forks_count|tostring)] | @tsv'
done | sort -u > "$P/forks-1.tsv"

# the forks of every fork that has any (forks_count > 0)
awk -F'\t' '$5 > 0 { print $1 }' "$P/forks-1.tsv" | while read -r r; do
  gh api "repos/$r/forks?per_page=100" --paginate \
    --jq '.[] | [.full_name, .pushed_at, .default_branch, .parent.full_name // "", (.forks_count|tostring)] | @tsv'
done | sort -u > "$P/forks-2.tsv"

cat "$P/forks-1.tsv" "$P/forks-2.tsv" | awk -F'\t' -v last="$LAST" '$2 >= last' > "$P/pushed-since.tsv"
```

A depth-3 fork is rare; repeat the second block on `forks-2.tsv` when any of its rows has `forks_count > 0`.

### Non-fork repos (the gap a fork listing misses)

A port that was uploaded as a fresh repo (a copy, not "Fork" on GitHub) never shows up in 1a. That is how
`Clysmic590/OneIOS-s25plus` (Galaxy S25+) and `SuperManzDev/OneiOS` were found only on 2026-11-29. Search names,
descriptions, READMEs and code:

```bash
for q in 'oneios in:name' 'oneios in:description' 'xnuhost in:readme' 'oneios in:readme' \
         '"iOS on Android" galaxy in:readme' 'OneOS oneios in:readme'; do
  gh api -X GET search/repositories -f q="$q" -f per_page=100 \
    --jq '.items[] | select(.fork | not) | [.full_name, .pushed_at, .default_branch, (.description // "" | gsub("[\t\n]"; " "))] | @tsv'
done | sort -u -t "$(printf '\t')" -k1,1 > "$P/search-repos.tsv"

# code search finds repos whose name and README say nothing (needs gh signed in)
for q in xnuhost drm2kgsl oneios-tool OneiOSDisplay; do
  gh search code "$q" --limit 100 --json repository --jq '.[].repository.nameWithOwner'
done | sort -u > "$P/search-code.txt"
```

Drop `akshaynexus/*` and the repos 1a already has:

```bash
cut -f1 "$P/forks-1.tsv" "$P/forks-2.tsv" | tr 'A-Z' 'a-z' | sort -u > "$P/known-forks.txt"
{ cut -f1 "$P/search-repos.tsv"; cat "$P/search-code.txt"; } | tr 'A-Z' 'a-z' | sort -u \
  | grep -v '^akshaynexus/' | comm -23 - "$P/known-forks.txt" > "$P/non-forks.txt"
```

### Open and recent PRs and issues

```bash
for r in akshaynexus/OneiOS akshaynexus/OneOS; do
  gh pr list -R "$r" --state open --limit 100 --json number,title,author,headRepositoryOwner,updatedAt \
    --jq ".[] | [\"$r\", .number, .author.login, .updatedAt, .title] | @tsv"
  gh pr list -R "$r" --state merged --search "merged:>=${LAST%T*}" --limit 100 --json number,title \
    --jq ".[] | [\"$r merged\", .number, .title] | @tsv"
  gh issue list -R "$r" --state open --limit 100 --json number,title,updatedAt \
    --jq ".[] | [\"$r issue\", .number, .updatedAt, .title] | @tsv"
done > "$P/prs-issues.tsv"
```

Review existing PRs with their authors. Skip duplicate backports.

### Compare candidate commits

The next step adds local Git remotes and fetches branches. Use a disposable audit checkout
if you need the existing checkout to remain unchanged.

```bash
cut -f1 "$P/pushed-since.tsv" | cat - "$P/non-forks.txt" | sort -u | while read -r r; do
  remote=f-$(printf '%s' "$r" | tr '/A-Z' '-a-z')
  git remote get-url "$remote" >/dev/null 2>&1 || git remote add "$remote" "https://github.com/$r.git"
  git fetch --quiet --no-tags "$remote" || { echo "$r	fetch-failed"; continue; }
  git for-each-ref --format='%(refname:short)' "refs/remotes/$remote" | while read -r b; do
    n=$(git rev-list --count --since="$LAST" "$b" --not --remotes=origin)
    [ "$n" = 0 ] || printf '%s\t%s\t%s\n' "$r" "$b" "$n"
  done
done > "$P/new-commits.tsv"
```

A non-fork repo often shares no history with `origin` (a fresh `git init` of a copied tree): `rev-list --not` then
counts every commit. Compare trees instead: `git diff --stat origin/main "$b" -- runtime kernel userland tools`,
and read the repo's own commits after its first.

Then the cross-check, so nothing already ported or refused is audited twice:

```bash
: > "$P/candidates.tsv"
while IFS=$'\t' read -r r b n; do
  printf '%s\t%s\t%s\tforks.md mentions the repo: %s\n' "$r" "$b" "$n" "$(grep -ci -- "$r" docs/forks.md || true)"
  # each new commit: named in forks.md already (Ported, Already here, Not taken), or in a commit message of main?
  git log --format='%h%x09%s' --since="$LAST" "$b" --not --remotes=origin | while IFS=$'\t' read -r h s; do
    if grep -q -- "$h" docs/forks.md; then v=known
    elif [ -n "$(git log origin/main --oneline --grep="$h" -1)" ]; then v=in-main
    else v=NEW; fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$v" "$r" "$b" "$h" "$s" >> "$P/candidates.tsv"
  done
done < "$P/new-commits.tsv" > "$P/census.tsv"
sort -u "$P/candidates.tsv" | awk -F'\t' '$1 == "NEW"' | cut -f2- > "$P/new.tsv"   # candidates to review
```

Short SHAs are matched as text: a fork that rewrote its history gets new SHAs for old work, so read each NEW
commit's subject against the last section of `docs/forks.md` before calling it new. A candidate refused in an earlier pass is skipped unless its reason no longer holds; say so.

## Review each change

Read the source diff before deciding. Verify the upstream revision, target branch, license,
affected models and any phone evidence. Check for equivalent code under a different SHA.
Record the decision, reason and source link in the survey.

| Candidate | Decision |
| --- | --- |
| Existing implementation | Link the matching commit and skip the duplicate. |
| Shared bug fix | Isolate the fix and include a regression test. |
| New device | Follow the [porting checklist](porting.md). Keep the profile hardware-specific. |
| Timing, GPU or display default | Preserve the current S24 Ultra default until [A/B validation](../CLAUDE.md#verification). |
| Unrelated VM or scheduling experiment | Defer to a separate review. |
| Apple files, swap, temporary probes or incompatible licensing | Exclude and record why. |

## Apply an approved backport

1. Keep each logical patch separate. Preserve author credit, licensing and upstream links.
   Port C runtime changes to the [matching Rust module](../runtime/RUST.md).
2. Keep hosted kernel changes under `#if XNU_HOSTED`. Check diagnostic gates before evaluating
   arguments. Follow the [kernel and GPU rules](../CLAUDE.md#runtime-and-kernel-changes).
3. Review `git diff origin/main...HEAD` and the working diff. Check the affected profiles,
   recovery path, thermal guards and packaging. Run the relevant host tests and repository checks.

```bash
.github/scripts/check-tracked-files.sh
.github/scripts/check-invariants.sh
```

4. Keep OneOS changes in the [app fork](https://github.com/akshaynexus/OneOS/tree/oneios).
   Review any submodule update separately and update the [interface](../oneos/interface.md)
   for ABI changes. Avoid importing unrelated README text, pins and remote URLs.
5. Update the survey with the result, outstanding tests and device evidence. Credit every
   contributing model using the [commit rules](../CLAUDE.md#commit-and-pr-attribution).
   Use the [tracker policy](agent-workflows.md#public-device-tracker) for phone results.

[Original survey procedure and historical assignments](https://github.com/akshaynexus/OneiOS/blob/06aefb0ae31653b13d43756cb82443c01aa40c97/docs/fork-backport.md)
