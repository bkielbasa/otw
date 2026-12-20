# OTW blog

Write-ups of findings made while building OTW, an operating system in Rust
that boots on bare metal and runs unmodified Windows programs by
reimplementing the Win32 API. Each post covers one finding that should be
useful to someone who never touches OTW: a surprising root cause in Windows,
Rust, a CPU, a compiler or a toolchain, how a real program actually behaves,
or a debugging technique that worked. The symptom, how it was tracked down,
the root cause, the fix, and what it teaches; OTW is the setting, not the
subject. Every detail comes from the project's issues, commits and code.

One Markdown file per finding, named `YYYY-MM-DD-short-slug.md` after the
date of the fixing commit, with `title`, `date`, `issue` and `tags` in the
front matter.

The blog site is built from this folder with Jekyll (GitHub Pages): the
post list, tag pages and Atom feed come from each post's front matter, using
the templates in `_layouts/` and `_includes/`.

The posts are the dated files in this folder; the site lists them. There is
no list to keep here.
