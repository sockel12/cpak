{{- printf "%s%s" site.Params.publishedURL (strings.TrimPrefix "/" (.OutputFormats.Get "markdown").RelPermalink) -}}
