"""Generate the static feathermail site from the templates here and the repo's Markdown docs.

Run from anywhere: python3 site/_build/build.py
Writes site/index.html, site/docs/index.html and site/404.html. The output is plain
static HTML; this script only exists so the docs page can be re-synced with the repo.
"""

import html
import posixpath
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
SITE = HERE.parent
ROOT = SITE.parent
REPO = "https://github.com/cloogmbh/feathermail/"
BASE = "https://feathermail.cloo-gmbh.de"

# id, nav title, source, heading shift (H2 in the source becomes h3 on the page by default)
SECTIONS = [
    ("overview", "Overview", "README.md"),
    ("cli", "CLI", "docs/cli.md"),
    ("configuration", "Configuration", "docs/configuration.md"),
    ("api", "API", "docs/api.md"),
    ("providers", "Provider mocks", "docs/providers.md"),
    ("mcp", "MCP", "docs/mcp.md"),
    ("recipes", "Recipes", "docs/recipes.md"),
    ("agents", "Agents", "AGENTS.md"),
    ("skill-feathermail", "Skill: feathermail", "skills/feathermail/SKILL.md"),
    ("skill-feathermail-setup", "Skill: feathermail-setup", "skills/feathermail-setup/SKILL.md"),
]
README_DROP = {"documentation", "contributing", "license"}

INSTALL = [
    ("curl", "Script", "curl -fsSL https://raw.githubusercontent.com/cloogmbh/feathermail/main/install.sh | sh", "For macOS and Linux. Puts the binary on your path."),
    ("brew", "Homebrew", "brew install cloogmbh/tap/feathermail", "For macOS and Linux. <code>brew services start feathermail</code> keeps it running."),
    ("docker", "Docker", "docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 ghcr.io/cloogmbh/feathermail", "Starts the server right away. Multi-arch image for amd64 and arm64, built <code>FROM scratch</code>."),
    ("cargo", "Cargo", "cargo install --locked --git https://github.com/cloogmbh/feathermail", "Builds from source with a Rust toolchain."),
]

# ---------------------------------------------------------------- highlighting

KW = {
    "ts": r"import|from|const|let|var|await|async|return|new|function|export|default|if|else|for|of|in|class|true|false|null|undefined|typeof",
    "python": r"import|from|def|return|class|if|else|for|in|True|False|None|with|as",
    "ruby": r"def|end|do|true|false|nil|if|else",
    "php": r"use|new|return|function|fn|true|false|null|if|else|foreach|as",
}
STR = r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\''
TPL = r"`(?:\\.|[^`\\])*`"
NUM = r"\b\d+(?:\.\d+)?\b"

RULES = {
    "ts": [("c", r"//[^\n]*|/\*[\s\S]*?\*/"), ("s", f"{TPL}|{STR}"), ("k", rf"\b(?:{KW['ts']})\b"), ("n", NUM)],
    "json": [("p", rf"(?:{STR})(?=\s*:)"), ("s", STR), ("k", r"\b(?:true|false|null)\b"), ("n", NUM)],
    "ini": [("c", r"^\s*[#;][^\n]*"), ("p", r"^[\w.]+(?==)"), ("s", r"(?<==)[^\n]+")],
    "yaml": [("c", r"(?:^|\s)#[^\n]*"), ("p", r"^\s*(?:-\s+)?[\w.-]+(?=:)"), ("s", STR), ("n", r"(?<=\s)\d+(?=\s*$)")],
    "python": [("c", r"#[^\n]*"), ("s", STR), ("k", rf"\b(?:{KW['python']})\b"), ("n", NUM)],
    "ruby": [("c", r"#[^\n]*"), ("s", STR), ("n", r"(?<![:\w]):\w+|\b\d+\b"), ("k", rf"\b(?:{KW['ruby']})\b")],
    "php": [("c", r"//[^\n]*"), ("s", STR), ("p", r"\$\w+"), ("k", rf"\b(?:{KW['php']})\b"), ("n", NUM)],
    "sh": [("c", r"(?:^|(?<=\s))#[^\n]*"), ("s", STR)],
}
ALIAS = {"js": "ts", "javascript": "ts", "typescript": "ts", "tsx": "ts", "env": "ini", "dotenv": "ini", "toml": "ini",
         "yml": "yaml", "bash": "sh", "shell": "sh", "zsh": "sh", "py": "python", "rb": "ruby"}


def tokens(code, lang):
    rules = RULES.get(lang)
    if not rules:
        return html.escape(code, quote=False)
    rx = re.compile("|".join(f"(?P<{n}{i}>{p})" for i, (n, p) in enumerate(rules)), re.M)
    out, pos = [], 0
    for m in rx.finditer(code):
        out.append(html.escape(code[pos:m.start()], quote=False))
        cls = m.lastgroup.rstrip("0123456789")
        out.append(f'<span class="t-{cls}">{html.escape(m.group(), quote=False)}</span>')
        pos = m.end()
    out.append(html.escape(code[pos:], quote=False))
    return "".join(out)


def highlight(code, lang):
    lang = ALIAS.get(lang, lang)
    if lang in ("console", "sh") and any(l.startswith("$ ") for l in code.split("\n")):
        lines = []
        for line in code.split("\n"):
            if line.startswith("$ "):
                lines.append('<span class="t-m">$ </span>' + tokens(line[2:], "sh"))
            else:
                lines.append(f'<span class="t-o">{html.escape(line, quote=False)}</span>' if line else "")
        return "\n".join(lines)
    return tokens(code, lang)


def highlight_html(page):
    def repl(m):
        lang, body = m.group(1), html.unescape(m.group(2))
        return f'<code class="language-{lang}">{highlight(body, lang)}</code>'
    return re.sub(r'<code class="language-([\w-]+)">(.*?)</code>', repl, page, flags=re.S)


# ---------------------------------------------------------------- install switcher

def install(prefix, heading_level=None):
    tabs, panels = [], []
    for i, (key, label, cmd, note) in enumerate(INSTALL):
        on = i == 0
        tabs.append(
            f'<button role="tab" type="button" id="{prefix}-t-{key}" data-key="{key}" aria-controls="{prefix}-p-{key}" '
            f'aria-selected="{"true" if on else "false"}"{"" if on else " tabindex=\"-1\""}>{label}</button>'
        )
        panels.append(
            f'<div role="tabpanel" id="{prefix}-p-{key}" aria-labelledby="{prefix}-t-{key}"{"" if on else " hidden"}>'
            f'<pre><code><span class="t-m">$ </span><span data-cmd>{html.escape(cmd).replace("/", "/<wbr>")}</span></code></pre>'
            f'<div class="install-foot"><p class="panel-note">{note}</p>'
            f'<button class="btn copy" type="button" data-copy aria-label="Copy the {label} command">Copy</button></div></div>'
        )
    return (
        f'    <div class="panel install" data-tabs data-group="install">\n'
        f'      <div class="panel-head">\n'
        f'        <div role="tablist" aria-label="Install with">{"".join(tabs)}</div>\n'
        f'      </div>\n'
        f'      {"".join(panels)}\n'
        f'    </div>\n'
        f'    <p class="install-more">Binaries for Linux, macOS and Windows are on <a href="{REPO}releases/latest">GitHub Releases</a>.</p>'
    )


# ---------------------------------------------------------------- markdown

def slug(text):
    text = re.sub(r"<[^>]+>", "", html.unescape(text)).lower()
    text = re.sub(r"[^\w\- ]", "", text)
    return re.sub(r"\s+", "-", text.strip())


class Doc:
    def __init__(self, present):
        self.by_path = {p: i for i, _, p in present}

    def resolve(self, url, src):
        if re.match(r"^[a-z]+:", url):
            return url
        path, _, frag = url.partition("#")
        sec = self.by_path.get(src)
        if not path:
            return f"#{sec}-{frag}" if frag else f"#{sec}"
        full = posixpath.normpath(posixpath.join(posixpath.dirname(src), path))
        if full in self.by_path:
            target = self.by_path[full]
            return f"#{target}-{frag}" if frag else f"#{target}"
        kind = "tree" if path.endswith("/") or "." not in posixpath.basename(full) else "blob"
        return f"{REPO}{kind}/main/{full}" + (f"#{frag}" if frag else "")

    def inline(self, text, src):
        slots = []

        def keep(s):
            slots.append(s)
            return f"\x00{len(slots) - 1}\x00"

        text = re.sub(r"`([^`]+)`", lambda m: keep(f"<code{' class=\"nw\"' if len(m.group(1)) <= 24 else ''}>{html.escape(m.group(1), quote=False)}</code>"), text)
        text = html.escape(text, quote=False)
        text = re.sub(
            r"\[([^\]]+)\]\(([^)\s]+)\)",
            lambda m: keep(f'<a href="{html.escape(self.resolve(html.unescape(m.group(2)), src))}">{m.group(1)}</a>'),
            text,
        )
        text = re.sub(r"(?<![\w/])(https?://[^\s<)]+[^\s<).,;:])", lambda m: keep(f'<a href="{m.group(1)}">{m.group(1)}</a>'), text)
        text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text)
        text = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])", r"<em>\1</em>", text)
        while "\x00" in text:
            text = re.sub(r"\x00(\d+)\x00", lambda m: slots[int(m.group(1))], text)
        return text

    LIST = re.compile(r"^(\s*)([-*+]|\d+\.)\s+(.*)$")
    FENCE = re.compile(r"^\s*(```+|~~~+)\s*([\w-]*)")

    def code_block(self, lines, i):
        line = lines[i]
        m = self.FENCE.match(line)
        mark, lang = m.group(1), m.group(2)
        indent = len(line) - len(line.lstrip())
        body = []
        i += 1
        while i < len(lines) and not lines[i].strip().startswith(mark):
            l = lines[i]
            body.append(l[indent:] if l[:indent].strip() == "" else l.lstrip())
            i += 1
        code = "\n".join(body)
        cls = f' class="language-{lang}"' if lang else ""
        return f"<pre><code{cls}>{highlight(code, lang) if lang else html.escape(code, quote=False)}</code></pre>", i + 1

    def list_block(self, lines, i, src):
        """Parse a (possibly nested) list including fenced code inside items."""
        items = []  # dicts: indent, ordered, parts
        while i < len(lines):
            line = lines[i]
            m = self.LIST.match(line)
            if m and (not items or len(m.group(1)) <= items[0]["indent"] + 8):
                items.append({"indent": len(m.group(1)), "ordered": m.group(2)[0].isdigit(), "parts": [m.group(3)]})
                i += 1
                continue
            if not items:
                break
            if self.FENCE.match(line) and (line.startswith((" ", "\t"))):
                block, i = self.code_block(lines, i)
                items[-1]["parts"].append(("html", block))
                continue
            if line.strip() and line.startswith((" ", "\t")):
                items[-1]["parts"].append(line.strip())
                i += 1
                continue
            if not line.strip():
                j = i + 1
                if j < len(lines) and (self.LIST.match(lines[j]) or lines[j].startswith(("  ", "\t"))) and lines[j].strip():
                    i = j
                    continue
            break

        def item_html(it):
            out, text = [], []
            for p in it["parts"]:
                if isinstance(p, tuple):
                    if text:
                        out.append(self.inline(" ".join(text), src))
                        text = []
                    out.append(p[1])
                else:
                    text.append(p)
            if text:
                out.append(self.inline(" ".join(text), src))
            return "".join(out)

        def build(idx, indent):
            ordered = items[idx]["ordered"]
            out = ["<ol>" if ordered else "<ul>"]
            while idx < len(items) and items[idx]["indent"] >= indent:
                if items[idx]["indent"] > indent:
                    sub, idx = build(idx, items[idx]["indent"])
                    out[-1] = out[-1].removesuffix("</li>") + sub + "</li>"
                    continue
                out.append(f"<li>{item_html(items[idx])}</li>")
                idx += 1
            out.append("</ol>" if ordered else "</ul>")
            return "".join(out), idx

        return build(0, items[0]["indent"])[0], i

    @staticmethod
    def cells(row):
        row = row.strip()
        row = row[1:] if row.startswith("|") else row
        row = row[:-1] if row.endswith("|") and not row.endswith("\\|") else row
        return [p.strip().replace("\\|", "|") for p in re.split(r"(?<!\\)\|", row)]

    def render(self, md, sec, src, toc, shift):
        lines = md.split("\n")
        out, para = [], []
        i = 0

        def flush():
            if para:
                out.append(f"<p>{self.inline(' '.join(l.strip() for l in para), src)}</p>")
                para.clear()

        while i < len(lines):
            line = lines[i]
            if self.FENCE.match(line):
                flush()
                block, i = self.code_block(lines, i)
                out.append(block)
                continue
            h = re.match(r"^(#{1,6})\s+(.*?)\s*#*$", line)
            if h:
                flush()
                level = len(h.group(1)) + shift
                i += 1
                if level < 3:
                    continue
                tag = min(level, 4)
                hid = f"{sec}-{slug(h.group(2))}"
                text = self.inline(h.group(2), src)
                if tag == 3:
                    toc.append((hid, re.sub(r"<[^>]+>", "", text)))
                out.append(f'<h{tag} id="{hid}"><a class="anchor" href="#{hid}">{text}</a></h{tag}>')
                continue
            if line.lstrip().startswith("|") and i + 1 < len(lines) and re.match(r"^\s*\|?\s*:?-{2,}", lines[i + 1]):
                flush()
                head = self.cells(line)
                i += 2
                rows = []
                while i < len(lines) and lines[i].lstrip().startswith("|"):
                    rows.append(self.cells(lines[i]))
                    i += 1
                t = ['<div class="table"><table><thead><tr>']
                t += [f"<th>{self.inline(c, src)}</th>" for c in head]
                t.append("</tr></thead><tbody>")
                for r in rows:
                    t.append("<tr>" + "".join(f"<td>{self.inline(c, src)}</td>" for c in r) + "</tr>")
                t.append("</tbody></table></div>")
                out.append("".join(t))
                continue
            if self.LIST.match(line):
                flush()
                block, i = self.list_block(lines, i, src)
                out.append(block)
                continue
            if line.startswith(">"):
                flush()
                quote = []
                while i < len(lines) and lines[i].startswith(">"):
                    quote.append(lines[i].lstrip(">").strip())
                    i += 1
                out.append(f"<blockquote><p>{self.inline(' '.join(quote), src)}</p></blockquote>")
                continue
            if not line.strip():
                flush()
            else:
                para.append(line)
            i += 1
        flush()
        return "\n".join(out)


def prepare(path, md):
    md = re.sub(r"\A---\n.*?\n---\n", "", md, flags=re.S)
    if path == "README.md":
        if "</picture>" in md:
            md = md.split("</picture>", 1)[1]
        parts = re.split(r"^(?=## )", md, flags=re.M)
        md = "".join([parts[0]] + [p for p in parts[1:] if p[3:].split("\n", 1)[0].strip().lower() not in README_DROP])
    return md


def build_docs():
    present = [s for s in SECTIONS if (ROOT / s[2]).exists()]
    missing = [s[2] for s in SECTIONS if not (ROOT / s[2]).exists()]
    doc = Doc(present)
    sections, nav = [], []
    for sid, title, path in present:
        toc = []
        body = doc.render(prepare(path, (ROOT / path).read_text()), sid, path, toc, shift=1)
        source = f'<p class="source">Source: <a href="{REPO}blob/main/{path}">{path}</a></p>' if path != "README.md" else ""
        sections.append(
            f'<section id="{sid}" aria-labelledby="{sid}-title">\n'
            f'<h2 id="{sid}-title"{' class="sr"' if sid == "overview" else ''}><a class="anchor" href="#{sid}">{title}</a></h2>\n{body}\n{source}\n</section>'
        )
        sub = "".join(f'<li><a href="#{h}">{t}</a></li>' for h, t in toc)
        nav.append(f'<li><a href="#{sid}">{title}</a>' + (f"<ol>{sub}</ol>" if sub else "") + "</li>")
    page = (HERE / "docs.html").read_text()
    page = page.replace("{{nav}}", "\n".join(nav)).replace("{{content}}", "\n\n".join(sections))
    (SITE / "docs").mkdir(exist_ok=True)
    (SITE / "docs/index.html").write_text(page)
    return missing


def version():
    return re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M).group(1)


def build_index():
    page = (HERE / "index.html").read_text()
    page = page.replace("{{install:hero}}", install("hi")).replace("{{install:start}}", install("si"))
    page = page.replace("{{version}}", version())
    (SITE / "index.html").write_text(highlight_html(page))


# ---------------------------------------------------------------- crawlers

LLMS_NOTES = {
    "README.md": "What feathermail is, how to install it, quickstart and use in tests",
    "docs/cli.md": "Every command and flag, waiting for mail, search syntax, --json output and exit codes",
    "docs/configuration.md": "Flags and environment variables, listening addresses, storage, SMTP, TLS, relay and Docker",
    "docs/api.md": "HTTP API under /api/v1: messages, waiting, live events, status and browser requests",
    "docs/providers.md": "Resend and Amazon SES mocks and the send API, so apps can keep their provider SDK",
    "docs/mcp.md": "Connecting Claude Code, Codex, Cursor and VS Code over MCP, and the tools it offers",
    "docs/recipes.md": "Laravel, Node, Next.js with Playwright, Django, Rails, Docker Compose, GitHub Actions and AI agents",
    "AGENTS.md": "Short reference for coding agents, also printed by feathermail --help-agents",
    "skills/feathermail/SKILL.md": "Agent skill for testing email flows",
    "skills/feathermail-setup/SKILL.md": "Agent skill for setting up feathermail in a project",
}


def build_crawler_files():
    present = [s for s in SECTIONS if (ROOT / s[2]).exists()]
    raw = "https://raw.githubusercontent.com/cloogmbh/feathermail/main/"
    (SITE / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {BASE}/sitemap.xml\n")
    urls = "".join(f"  <url><loc>{BASE}{p}</loc></url>\n" for p in ("/", "/docs/"))
    (SITE / "sitemap.xml").write_text(
        f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n{urls}</urlset>\n'
    )
    links = "\n".join(f"- [{title}]({raw}{path}): {LLMS_NOTES[path]}" for _, title, path in present)
    (SITE / "llms.txt").write_text(
        "# feathermail\n\n"
        "> A local SMTP server and inbox for development and tests. Apps send mail to localhost:1025; "
        "people read it in the web UI at localhost:8025, tests wait for it with the CLI or the HTTP API, "
        "and coding agents check it over MCP. One static Rust binary, MIT licensed.\n\n"
        f"Version {version()}. Install with `brew install cloogmbh/tap/feathermail`, "
        "`docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 ghcr.io/cloogmbh/feathermail` or the binaries on GitHub Releases.\n\n"
        f"## Docs\n\n{links}\n\n"
        f"## Optional\n\n- [All docs in one file]({BASE}/llms-full.txt)\n"
        f"- [Source code]({REPO})\n- [Changelog]({raw}CHANGELOG.md)\n"
    )
    full = [f"# feathermail\n\nSource: {REPO}\nWebsite: {BASE}/\n"]
    for _, title, path in present:
        md = prepare(path, (ROOT / path).read_text()).strip()
        if path == "README.md":
            md = re.sub(r"<[^>]+>", "", md).strip()
        full.append(f"<!-- {path} -->\n\n{md}\n")
    (SITE / "llms-full.txt").write_text("\n\n".join(full))


if __name__ == "__main__":
    build_index()
    missing = build_docs()
    (SITE / "404.html").write_text((HERE / "404.html").read_text())
    build_crawler_files()
    print("built index.html, docs/index.html, 404.html, robots.txt, sitemap.xml, llms.txt, llms-full.txt")
    print("missing docs:", ", ".join(missing) or "none")
