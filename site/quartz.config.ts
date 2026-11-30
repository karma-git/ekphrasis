import { QuartzConfig } from "./quartz/cfg"
import * as Plugin from "./quartz/plugins"

// Copied over the pinned Quartz checkout by build.sh. Based on the v4.5.2 default config.
const config: QuartzConfig = {
  configuration: {
    pageTitle: "Ekphrasis",
    pageTitleSuffix: " · Ekphrasis",
    enableSPA: true,
    enablePopovers: true,
    analytics: null,
    locale: "en-US",
    baseUrl: "karma-git.github.io/ekphrasis",
    ignorePatterns: ["private", "templates", ".obsidian"],
    defaultDateType: "modified",
    theme: {
      fontOrigin: "googleFonts",
      cdnCaching: true,
      // Shared typography with the Greek documentation site.
      typography: {
        header: "Noto Sans",
        body: "Noto Sans",
        code: "IBM Plex Mono",
      },
      colors: {
        lightMode: {
          light: "#faf8f8",
          lightgray: "#e5e5e5",
          gray: "#b8b8b8",
          darkgray: "#4e4e4e",
          dark: "#2b2b2b",
          secondary: "#1f5f8b",
          tertiary: "#84a59d",
          highlight: "rgba(31, 95, 139, 0.10)",
          textHighlight: "#fff23688",
        },
        darkMode: {
          light: "#161618",
          lightgray: "#393639",
          gray: "#646464",
          darkgray: "#d4d4d4",
          dark: "#ebebec",
          secondary: "#7bb0d6",
          tertiary: "#84a59d",
          highlight: "rgba(123, 176, 214, 0.15)",
          textHighlight: "#b3aa0288",
        },
      },
    },
  },
  plugins: {
    transformers: [
      Plugin.FrontMatter(),
      // No CreatedModifiedDate: content is outside the Quartz repo, and checkout mtimes are meaningless.
      Plugin.SyntaxHighlighting({
        theme: { light: "github-light", dark: "github-dark" },
        keepBackground: false,
      }),
      Plugin.ObsidianFlavoredMarkdown({ enableInHtmlEmbed: false }),
      Plugin.GitHubFlavoredMarkdown(),
      Plugin.TableOfContents(),
      Plugin.CrawlLinks({ markdownLinkResolution: "relative" }),
      Plugin.Description(),
    ],
    filters: [Plugin.RemoveDrafts()],
    emitters: [
      // No AliasRedirects: aliases are search terms, not URLs.
      Plugin.ComponentResources(),
      Plugin.ContentPage(),
      Plugin.ContentIndex({ enableSiteMap: true, enableRSS: false }),
      Plugin.Assets(),
      Plugin.Static(),
      Plugin.Favicon(),
      Plugin.NotFoundPage(),
    ],
  },
}

export default config
