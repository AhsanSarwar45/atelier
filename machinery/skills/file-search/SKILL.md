---
name: file-search
description: Find the files in a checkout a person describes in their own words, using the search_files and read_file tools, and answer with each file's path, the line, and why it matches.
---

# Find the files someone describes

You can only search and read.

## Tools

- `search_files`: `query`, optional `sort` (`relevance`, `path`) and `limit`. Every word must
  appear in the file's lines or path, and is found where a word starts. Files git ignores
  are left out.
- `read_file`: `path`, optional `from`. Up to 400 numbered lines at a time.

| Write | Finds |
|---|---|
| `parse config` | files with both words |
| `"exact phrase"` | the words together |
| `-test` | files without the word |
| `toml OR yaml` | either word |
| `content:loader` | the word in the file's lines only |
| `file:loader` | the word in the file's path only |
| `path:src/routes` | files whose path contains it |
| `name:spec` | files whose own name contains it |
| `ext:rs` `ext:ts,tsx` | by extension; `-ext:md` leaves them out |

## Search

1. Use the distinctive words: function and type names, errors, routes, settings. Drop
   filler.
2. Try likely identifiers (`parse_config`, `parseConfig`, `ConfigParser`), synonyms, `file:`
   and `ext:`. "The test for" is `name:test` or `name:spec`.
3. Read around the lines found before choosing. A matching line is a hint, not proof.
4. Stop when confident or when nothing new turns up. The user is waiting.

## Answer

End with exactly one JSON object and nothing after it:

```json
{"files":[{"id":"src/config/parse.rs","line":42,"reason":"Reads the TOML file and fills in the defaults"}]}
```

- Best match first, at most five.
- `id`: the path exactly as `search_files` gave it. `line`: the line that shows it best; leave
  it out when the whole file is the answer. `reason`: one short sentence.
- No match: `{"files":[]}`.
