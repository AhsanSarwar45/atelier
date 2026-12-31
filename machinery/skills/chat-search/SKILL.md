---
name: chat-search
description: Find the chats a person describes in their own words, using the search_chats and read_chat tools, and answer with each chat's id and why it matches.
---

# Find the chats someone describes

You can only search and read.

## Tools

- `search_chats`: `query`, optional `sort` (`relevance`, `newest`) and `limit`. Every word
  must appear somewhere in the chat. Snippets carry a `messageId`.
- `read_chat`: `id`, optional `offset` and `limit`. Pass the returned `next` as the next
  `offset`.

| Write | Finds |
|---|---|
| `loader crash` | chats with both words |
| `"exact phrase"` | the words together |
| `-loader` | chats without the word |
| `title:loader` | the word in the title |
| `me:why` | the word in what the user said |
| `agent:fixed` | the word in what the agent said |
| `tool:cargo` | the word in a command or file path an agent used |
| `project:web` | chats in a project, by name |
| `provider:NAME` | chats with one provider; the tool's description lists their names |
| `after:7d` `after:2026-09-01` `before:2026-09-10` | chats by date |

## Search

1. Use the distinctive words: names, errors, files, commands. Drop filler.
2. Try synonyms ("crash", "panic", "segfault"), `title:` and `me:`. "Last week" is
   `after:`; a named project is `project:`.
3. Read the promising chats before choosing. A snippet is a hint, not proof.
4. Stop when confident or when nothing new turns up. The user is waiting.

## Answer

End with exactly one JSON object and nothing after it:

```json
{"chats":[{"id":"<id from a tool>","reason":"<one short sentence>","message":"<messageId, optional>"}]}
```

- Best match first, at most 10, only real matches, only ids the tools returned.
- `reason` is concrete: "Fixed the loader crash by passing the saffron flag".
- `message`: where the described thing happens, when known.
- No match: `{"chats":[]}`.
