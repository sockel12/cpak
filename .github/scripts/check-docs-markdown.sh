#!/usr/bin/env bash
# Checks the Markdown that the documentation build writes next to the HTML:
# llms.txt, llms-full.txt and one .md per page.
set -euo pipefail

site=${1:?usage: check-docs-markdown.sh <directory of the built site>}
failed=0
fail() {
  echo "error: $*" >&2
  failed=1
}

for f in llms.txt llms-full.txt; do
  [ -s "$site/$f" ] || fail "$site/$f is missing or empty"
done
[ "$failed" = 0 ] || exit 1

base=$(sed -n 's/^Base URL: //p' "$site/llms.txt")
[ -n "$base" ] || fail "llms.txt has no 'Base URL:' line"

pages=0
while IFS= read -r html; do
  pages=$((pages + 1))
  md=${html%.html}.md
  rel=${md#"$site"/}
  [ -s "$md" ] || fail "$rel is missing or empty, but ${html#"$site"/} exists"
  grep -qF "]($rel)" "$site/llms.txt" || fail "llms.txt does not list $rel"
  grep -qxF "URL: $base$rel" "$site/llms-full.txt" || fail "llms-full.txt does not contain $rel"
done < <(find "$site" -name '*.html' | sort)
[ "$pages" -gt 0 ] || fail "no HTML pages in $site"

generated=$(find "$site" -name '*.md' -o -name 'llms*.txt' | sort)
while IFS= read -r f; do
  rel=${f#"$site"/}
  if grep -nE '\{\{[<%]|__hugo_ctx' "$f" >&2; then
    fail "$rel still contains a shortcode"
  fi
  if grep -nE '\]\(/' "$f" >&2; then
    fail "$rel has a link that starts with /, which does not work below $base"
  fi
  while IFS= read -r target; do
    path=${target%%#*}
    case $path in
      "$base"*) path=$site/${path#"$base"} ;;
      http://* | https://* | mailto:*) continue ;;
      *) path=$(dirname "$f")/$path ;;
    esac
    [ -e "$path" ] || fail "$rel links to $target, which the site does not have"
  done < <(grep -oE '\]\([^) ]+\)' "$f" | sed -E 's/^\]\((.*)\)$/\1/' | sort -u)
done <<< "$generated"

[ "$failed" = 0 ] || exit 1
echo "checked $pages pages and their Markdown"
