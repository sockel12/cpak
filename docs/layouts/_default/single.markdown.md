{{ partial "markdown/page.md" (dict "page" .) | strings.TrimRight "\n" }}
