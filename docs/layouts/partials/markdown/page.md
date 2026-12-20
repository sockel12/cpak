{{- $p := .page -}}
{{- $url := partial "markdown/url.md" $p -}}
{{- $body := $p.RenderShortcodes -}}
{{- $body = replaceRE `\]\(/([^)#\s]*)\.(?:html|md)` (printf "](%s${1}.md" site.Params.publishedURL) $body -}}
{{- $body = replaceRE `\]\(#` (printf "](%s#" $url) $body -}}
# {{ $p.Title }}
{{ if .address }}
URL: {{ $url }}
{{ end }}
> {{ $p.RawSummary }}

{{ trim $body "\n" }}
{{ if $p.IsHome }}
## Sections

{{ range $p.Sections.ByWeight }}- [{{ .Title }}]({{ partial "markdown/url.md" . }}): {{ .RawSummary }}
{{ end }}
{{- else if and $p.IsSection (not $p.Params.nolist) }}
{{ range $p.Pages.ByWeight }}- [{{ .Title }}]({{ partial "markdown/url.md" . }}): {{ .RawSummary }}
{{ end }}
{{- end -}}
