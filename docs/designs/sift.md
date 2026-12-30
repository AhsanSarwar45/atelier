# Sift: find, score, translate and watch videos

Task #116. Design only; the build tasks are listed at the end.

## The problem

Sift is a separate app. It searches YouTube and Bilibili for the user's
topics, scores each video with AI, translates foreign ones and plays them. It
runs as its own Python service with its own address, its own look and its own
AI account setting. A user who wants to question a claim in a video has to
leave the video and start a chat somewhere else.

Inside Atelier, Sift can use Atelier's accounts, components and phone access,
and a chat can sit beside the video. Most Atelier users will never want it, so
it must cost them nothing.

## Requirements

1. Sift is part of Atelier, with public code. It is disabled by default, and
   while it is disabled nothing of it runs, loads or downloads.
2. The backend is Rust. No part of the Python service stays.
3. Sift is a top-level page. It is never a tab in a project.
4. Pages use Atelier's components and styles. A missing component is added to
   the shared library, not to Sift.
5. The video fills the content width. The score and the description are below
   it in two columns.
6. A chat opens inside the video page. It starts only when the user opens it.
   A video can have several. They are listed under a predefined project called
   Sift and have full access.
7. The scoring AI is a setting with provider, account, model and effort. It
   offers only models that support image input and web search.
8. Every scored video has its claims checked on the web. Usage is shown as a
   share of the account's weekly limit.
9. Scoring is objective and leaves no room for the AI's own view. Only a primary
   source is evidence, and the same rules hold for every country and every side.
   A viewpoint never changes a score. Recent videos come first, concrete content
   counts, and speculation presented as fact scores low. No video is rejected
   outright.
10. Foreign videos are translated before they appear in For you. English
    speech replaces the original speech and the other sounds stay. Languages
    the user understands are never translated.
11. Pages, first frames and seeking are at least as fast as the budgets below.
12. When YouTube refuses requests, the video the user opened comes first, and
    the page says what is happening.
13. Sift works on the phone through Atelier's remote access.
14. Additions to today's Sift: listening with the phone locked (Android), a
    transcript beside the video, notifications for very high scores, places in
    the queue for videos that take another view, claims shown in the video when
    they are made, and touch gestures in the player.
15. Topics, scores, ratings and history move over. The old app is retired only
    after a side-by-side comparison shows that the new one matches.
16. Speech runs in its own process with its own memory limit, outside
    Atelier's service limit. That limit is never raised.

## When Sift is disabled

The switch is stored in Atelier's settings database as
`workbench.sift.enabled` and is `false` until the user enables it. The browser
also starts from `false`, so nothing appears while the setting loads.

| Part | While disabled | How the test proves it |
|---|---|---|
| Processes | None started | The server's child process list, after 10 minutes |
| Background jobs | The supervisor, which starts every job, does not exist | A counter of running Sift jobs reads 0 |
| Database | No `sift.db` in a new install; an existing one stays closed | Open files of the server process |
| Downloads and network | No requests | A local test server records 0 requests |
| Server routes | `/api/sift/*` returns 404 `sift_disabled` | HTTP request |
| Menu entry | Not in the toolbar or the phone menu | Browser test |
| Page code | No Sift file is requested on any page | The browser's network list |
| Chats | No Sift project | Project list |

Two things exist in every install: the switch itself in Settings, and the
unused code and page files inside the binary, which no page requests.

`/sift` shows a loading state until the setting is known. While Sift is
disabled it says so, links to Settings > Sift and requests no other Sift file.

**Enabling** opens a dialog that shows the download size, the disk space needed
and the scoring AI, filled in with the user's default account. About 0.9 GB is
downloaded, and about 1.2 GB of disk space is needed. Nothing is downloaded before
the user confirms. Sift then goes through named states, each
with one next step, like remote access does (`server/src/remote.rs`):

| State | Shown as |
|---|---|
| Downloading | The item, its size and percent. Pages and playback work once yt-dlp is ready; speech follows. |
| Ready | Nothing |
| Needs something | The missing item by name, such as "ffmpeg is not installed", and what does not work without it |
| Failed | The reason and Try again |

**Disabling** cancels every job, ends running Sift chats, stops all of their
processes within 5 seconds, closes the database, archives the Sift project and
removes the menu entry. The data stays on disk.

A separate **Delete Sift's data** button is available while Sift is disabled. It
removes the data, the Sift project and its chats, after a confirmation that
states the size and the number of chats.

## How it works

```mermaid
flowchart LR
  subgraph Atelier server
    R[Sift routes] --> DB[(sift.db)]
    J[Sift jobs] --> DB
    J --> AI[AI run service]
    R --> M[Media relay]
  end
  AI --> P[Claude or Codex CLI]
  J --> Y[yt-dlp]
  J --> W[Bilibili]
  J --> U[RuTube]
  M --> V[Video servers]
  J --> S[atelier-speech, own memory limit]
  B[Sift pages] --> R
  B --> C[Video chat]
```

1. The user adds a topic. The scoring AI divides it into 16 subjects and writes
   search phrases for each.
2. A search runs every hour. A quick AI request estimates from each title how
   promising the video is, and translates foreign titles.
3. Sift reads the whole transcript, checks the main claims on the web and
   scores the video.
4. A foreign video is translated. It then appears in For you.
5. The user watches it on the video page, can open the transcript or a chat
   beside it, and likes or dislikes it. These ratings teach the scoring what the
   user considers good.

### Where the code and data are

| Part | Place |
|---|---|
| Server | `server/src/sift/`, with its routes under `/api/sift` |
| Speech program | `speech/`, a separate crate that the server build does not include |
| Pages | `src/app/sift/page.tsx`, `src/app/sift/video/page.tsx`, `src/sift/` |
| Shared AI runs | `server/src/ai_run/`, used by Sift and by Atelier's other one-off requests |
| Data | `<data dir>/sift/`: `sift.db`, `tools/`, `models/`, `cache/`, `chats/` |

Code outside these folders may use Sift in six places only: the route mount,
the start of its supervisor, the settings section, the menu entry, the window
in which a video plays over every page, and the `atelier sift` command. A check script looks for Sift's name and imports and
fails on any other use. This keeps Sift removable without a module system.

Where Atelier itself must behave differently, it gets a general feature that
does not name Sift: a project managed by Atelier, a link and extra context on a
chat, a page that delays a reload, and the free room that a page has between its
bars for something that floats over it.

`cache/` is limited to 2 GB, as today, and the oldest files are removed first.

`sift.db` has these tables: `topic`, `phrase`, `video`, `transcript`,
`reading` (sections, claims, sources, web checks, the level for each criterion,
verdict, summary, sound report, AI-writing evidence and the common-view answer,
with the provider, model, effort and date that made them), `translation`, `viewer`
(rating, saved, watched, position), `creator`, `criterion`, `video_chat`,
`job` and `setting`.

### The video page

```text
Closed (default)                      Open
+------------------------------+     +-------------------+----------+
|                              |     |                   | Chat     |
|            video             |     |       video       | Transcr. |
|                              |     |                   |          |
+------------------------------+     +-------------------+          |
| title, creator, actions      |     | title, actions    |          |
| score, verdict   |           |     | verdict |         |          |
+------------------+  Up next  |     +---------+ Up next |          |
| Overview  Claims |           |     | tabs    |         | message  |
| Sources  Score   |           |     |         |         |          |
+------------------+-----------+     +---------+---------+----------+
```

Below the video come the score and the verdict: whether the video is worth the
time. Four tabs hold the rest, one question each:

| Tab | Content |
|---|---|
| Overview | Summary, speaker, viewpoint, sections |
| Claims | How many are confirmed, partly true, disputed or false, then each claim in the order in which it is made, with the pages that decide it first |
| Sources | How many are primary sources, then each source with what it is, where its information comes from and who is behind it |
| Score | What raised and lowered the score, the signs of an AI-written script, the sound |

A row shows one line and opens for the rest; its time plays the video from
there, and the row of what is playing is marked. "Why this score" and the claim
counts beside the verdict open their tab. The address keeps the open tab. On a
phone the tabs stay below the player while the page scrolls.

**Claims in the video.** When a claim is made, a box in the top right corner
shows it with its verdict for 12 seconds of the user's time. Pressing it shows
what the web check found and its links, and keeps it open until it is closed.
The seek bar marks every claim in the colour of its verdict. The Claims button,
"Show claims" on a phone, turns the box off for all videos.

The side panel is closed until the user presses Chat or Transcript, so the
video keeps its full width by default. On a phone the player stays at the top
and the panel is a sheet below it.

**Mini player.** On a phone, upright or on its side, a video fills the window without
the top bar. The Minimize button at its top left, a pull downwards or Back turns it
into a mini player like YouTube's: only the video, which plays on in a corner over the
lists, with Play or Pause and Close on it. A tap opens it again, a finger moves it to
any corner, and two fingers change its size. It plays on over every other page of
Atelier, too, clear of the page's bars and of a chat's message box. A tap there opens
the video over that page, and Back or Minimize returns to the page as it was. The end
of a list or a chat can always be scrolled to above the mini player. A pull follows
the finger; it completes when it is quick or goes a quarter of the way, and otherwise
returns. In full screen the middle of the video is pulled, since the sides change
brightness and volume. Another video takes the place of the one that plays. On a wide
screen a video has its own page and stops when the user leaves it.

**Floating video.** In the Android app a video that plays moves into a
picture-in-picture window when the user leaves the app, from its page, from the mini
player or from full screen. The window has only the video, with Play or Pause. A tap
returns to Atelier as it was, and closing the window pauses the video. A paused video
does not float.

**Icon.** The Android app has a second icon, for Sift, while Sift is enabled. It opens
Sift in the same window: the video if one was open last, otherwise the lists. Atelier's
icon opens the last page of Atelier, over which the video plays on as the mini player.

## Feature list

Every feature of today's Sift, with the decision for each one. "Same" means the
behaviour of the old app's source code at its commit "Save Sift as it runs today,
before the rebuild in Atelier". That code is not public. Each build task says where
to find it and the detailed list of its behaviour.

| Feature | Decision | In Atelier |
|---|---|---|
| **Frame** | Keep | Five sections: For you, All videos, Library, Creators, Topics |
| Own header, home link and hash addresses | Change | Sift's own top bar in place of Atelier's toolbar: back to Atelier, the sections, search, status, terminal and settings. On a phone the sections are at the lower edge, and a video has no top bar. The addresses are `/sift` and `/sift/video?id=` |
| Icons with labels and tooltips | Keep | Atelier's tooltip component |
| Toast messages | Keep | Atelier's toast |
| Theme follows the system | Change | Follows Atelier's theme setting |
| Status badge: scoring, searching, paused, limit reached | Keep | Updated through Atelier's live connection, not every 5 seconds |
| Page titles | Keep | The section or video title |
| Going back restores the scroll position | Keep | Same |
| A visited page draws at once from memory, then updates | Keep | Atelier's `useSynced`, extended to keep a page's last data after the page closes |
| Page errors with a reason and Try again | Keep | Atelier's error component |
| **For you:** only scored, unwatched, not disliked videos, foreign ones once translated | Keep | Same |
| Order by score with variety across creators, viewpoints, subjects and titles | Keep | Same points as today |
| Places for videos that take another view | Change | New: one video in five of those that are scored, see Scoring |
| Large first video, smaller rows below | Keep | Same |
| Topic and date filters | Keep | Same, and kept after a reload |
| Empty states | Keep | A new shared empty state component |
| **Video card:** thumbnail, duration, resume bar, title, creator, age, views | Keep | Same, including images loaded directly from the video site |
| Score, score bar and icons for what changed it | Change | In lists the bar is a ring of one size on every card, so that scores compare at a glance; the points it lost follow it as a fainter arc |
| Titles stay in their language when the user understands it | Keep | Same |
| Original title below the English title | Keep | Same |
| Like, dislike and save without opening the video | Change | New: buttons on each card, and Undo after a card leaves the list |
| 30 videos at a time while scrolling | Keep | In a new shared virtual grid |
| **All videos:** search and sort by score, date and time added | Keep | Same |
| Scored videos and the whole queue in one list | Change | A filter: Scored, Queued, Failed, Not queued |
| **Library:** Saved, Continue watching, Watched | Keep | Same |
| **Creators:** list, search, sort, reputation, creator page | Keep | Same |
| **Topics:** add, pause, edit, delete, view subjects and phrases | Keep | Same; the question before deleting uses Atelier's dialog |
| Search now | Keep | Same |
| The first 8 videos of a new topic are scored even after the daily limit | Keep | Same |
| New uploads of creators with a good reputation are looked up | Keep | Same |
| Three topics created on first start | Drop | A new user starts with an empty list and an Add topic button |
| Unlimited queue of unscored videos | Change | At most 100 queued videos per topic; the rest are kept for 30 days, see Background work |
| **Video page:** video over the full width, two columns below | Keep | Same |
| Like, dislike, save, watched, open on the site | Keep | Same; dislike still removes the video from For you |
| Score now | Keep | Same; it also works after the daily limit is reached |
| Creator reputation badge | Keep | Same |
| Score breakdown by criterion, with reasons | Keep | In the Score tab. Also names the model and date |
| Verdict and summary | Keep | Same |
| Sections with relevance, or the uploader's chapters | Keep | Same |
| Claims with web check, verdict and links | Change | For every scored video, in the Claims tab, and in the corner of the video when the claim is made |
| Who speaks in the video and who funds them | Keep | Same, from the web check |
| Viewpoint note, marked as not part of the score | Keep | Same |
| Source list with trust and use | Change | The type of each source, its origin and who is behind it, without an opinion on whom to trust |
| Sound report with places to listen | Keep | Same |
| AI-writing evidence with quotes | Keep | Same |
| Up next: six videos, no autoplay | Keep | Same |
| Transcript view | Change | New: a searchable transcript beside the video |
| Chat about the video | Change | New: see Video chats |
| **Translation** starts when a foreign video is opened, ahead of the queue | Keep | Same; it starts at the user's position |
| Translation progress, and Try again after a failure | Keep | Same |
| **Player:** autostart, resume, position saved every 10 seconds | Keep | Also saved when Atelier restarts |
| Watched at 90% | Keep | Same |
| Speed from 0.25 to 4 with preserved pitch | Keep | Same |
| Quality menu with Auto | Keep | Same |
| English or original audio | Keep | One control |
| English voice that matches the speaker's pitch | Keep | Same, one voice per video |
| Captions, translated or original | Keep | Same |
| SponsorBlock with skip, show or off, and undo | Keep | Same; YouTube only |
| Seek bar with chapter marks, segments and a label | Keep | A new shared component |
| Current chapter beside the time | Keep | Same |
| Theater and full screen | Keep | Same; on an iPhone the player fills the window |
| Picture-in-picture | Change | Where the browser supports it. In the Android app it starts when the user leaves: see The video page |
| Mini player on a phone | Change | New: see The video page |
| Volume and mute | Keep | Same |
| Two taps on a side of the video jump 10 seconds | Change | New: on a touch screen, see The player |
| Slides for brightness and volume in full screen | Change | New: on a touch screen, see The player |
| Media keys and lock-screen controls | Change | Also seek position and next video |
| Listening with the phone locked | Change | New: an audio-only mode, see The player |
| Errors with a reason, Retry and a link to the site at the same time | Keep | Adds "YouTube is refusing requests" with the next attempt |
| Loading indicator after 0.25 seconds | Keep | Same |
| YouTube's own player as a fallback | Change | In an embedded frame, with no YouTube script in Atelier's page |
| Bilibili uploads with several parts as one timeline | Keep | Same |
| About 25 keyboard shortcuts and their list | Change | Same keys; ignored while the user types in the chat |
| **Settings:** points for 15 criteria, with Reset | Keep | Settings > Sift |
| Up to 20 own criteria, with 12 suggestions | Keep | Same |
| Search interval, daily limit, pause | Keep | Same defaults: every hour, 120 videos a day |
| Scoring model and Claude account | Change | Provider, account, model and effort |
| Languages the user understands | Change | A new user starts with English and adds others; the import carries over the old app's list |
| SponsorBlock categories | Keep | Same defaults |
| Phone address and QR code | Drop | Atelier's remote access does this |
| **Phone layout** with a fixed player | Keep | Same, with Atelier's phone components |
| Separate installable app | Drop | Atelier is already installable |
| Interface stored for offline start | Drop | Atelier has no offline copy; Sift's could open but showed no data |
| Reload when a new version is installed | Change | Atelier waits while a video page is open |
| Notifications | Change | New: for very high scores, see Notifications |

## Scoring

### Steps for one video

| Step | What it reads | Default | Result |
|---|---|---|---|
| Transcript | Captions, or speech recognition when there are none | On this computer, no AI usage | Text with times |
| Reading | The whole transcript, up to 450,000 characters (130,000 for Chinese and Japanese). Of a longer one, five passages spread over the video | Opus, high effort | Sections, up to 6 claims, and what each source is |
| Web check | Only the claims, the video's details and its sources, never the transcript | Opus, high effort, web search and web pages only | The pages found for each claim: what each one is and what it shows. Who made the video |
| Second web check | The claims for which only reports were found, with those reports | As the web check | The primary source behind the reports, when there is one |
| Score | 12 frames, the transcript, the claims with their verdicts, up to 10 of the user's ratings | Opus, high effort | A level for each criterion that is not counted, a verdict, a summary, the final English title |
| Sound | Up to three clips of 25 seconds, after the score | On this computer, no AI usage | Points for loud music and sound effects |

The arithmetic stays the same: a video starts at 50, each criterion adds or
removes points, and the total is limited to 0–100.

| Criterion | Lowest | Highest |
|---|---|---|
| Reasoning | −40 | +15 |
| Research, flow | −15 | +15 |
| First-hand | −10 | +20 |
| Sources, recency | −15 | +10 |
| Insight, creators the user rated | −10 | +10 |
| Calm, visuals | −5 | +5 |
| Title | −5 | 0 |
| AI-written script, off topic | −50 | 0 |
| Loud music, sound effects | −5 | 0 |

### What counts as evidence

The old app asked the AI which sources can be trusted, and so the AI's own view
went into the scores. It rated 31 news sources as "strong", among them Bloomberg,
Reuters, NPR and the BBC. Sift does not ask that question. The AI only names what a
page or a person is and what it shows. `evidence.rs` decides what that proves, with
the same rules for every country and every side.

| Type | Primary source |
|---|---|
| Data, published by the body that collected it | Yes |
| Document: law, court record, contract, filing, record of what somebody said | Yes, for a claim about what was written, decided or said |
| Study in a peer-reviewed journal. The journal, its publisher or an index of journals has to say so, not only the author | Yes |
| Estimate from data with a published method. One in a research paper also has to be peer reviewed | Yes |
| First-hand: people on what they lived, saw or did | Yes |
| Study without peer review, such as a preprint or a think tank's report | No |
| Estimate without a published method, also from experts and officials | No |
| Index, ranking or score made from judgements, such as a democracy index | No |
| Statement: what a government, authority or company asserts beyond its own acts or about its own products, also in an official report, interview or testimony | No |
| Report: a newspaper, news agency, broadcaster or encyclopedia | No, it is a lead |
| Opinion | No |

These rules are counted in code:

- A page decides a claim only when it is a primary source, the AI opened it, and it
  names what makes it one. Pages that support and contradict a claim make it
  "disputed".
- The AI also names who published each page: who made the evidence, somebody who
  holds the whole of it unchanged, such as a journal or a register, or somebody
  else. A page of somebody else is a report, whatever it quotes. So a witness or a
  company in an article is a lead to the original, and decides nothing.
- An interpretation or a prediction is decided only by data, a peer-reviewed study
  or an estimate with a published method. Documents and witnesses are context for
  it, because they prove what was decided or lived, and not why.
- The work of somebody who speaks in the video, or who made it, supports a claim
  only partly until an independent page supports it too. A document is excepted: it
  proves its own words.
- A report is never evidence and never ignored. It shows that a primary source may
  exist, and the second web check follows it there.
- Without a primary source a claim is "unverified". That is neither true nor false.
- The levels for research, sources and reasoning are calculated from the claims and
  the types of the sources. The AI cannot change them.
- A false main claim keeps research at 25 of 100 and reasoning at 10.
- A prediction gets more than 30 for reasoning only when the video states what
  speaks against it, and at most 20 when it is presented as certain.
- A quote that the transcript does not contain is removed.

The AI still rates how a video is made: flow, concrete content, calm, visuals,
title, and signs of an AI-written script. It is told that its knowledge of the
subject is no evidence, and that every rating has to stay the same when the sides
are exchanged. No test proves that nothing of its own view is left there.

### Web check

- Every video with claims is checked before it gets a score. If the check fails
  twice, the video is Failed with the reason, and Score now tries again. Today's
  Sift scores such a video without the check.
- A usage limit, a sign-out or a lost connection does not count as a try. A video
  that already has a score keeps it until the new one is ready.
- A video without claims needs no check, and the page says "No claims to check".
  A video without speech is one of these. It is scored from its title,
  description and frames, as today.
- A link counts only if the provider's search returned it or its page was opened.
  Any other link is removed.
- A provider that does not report these links is not offered for scoring.
- The old app's checks took the word of the media, so they are not imported. All
  imported videos are checked and scored again, best first, taking turns with new
  videos. Until then they keep their old score with the mark "Claims not checked
  yet".

### The AI settings

Settings > Sift has three AI settings. Each has provider, account, model and
effort.

| Setting | Used for | Default |
|---|---|---|
| Scoring | Reading, web checks, score with the final English title, search plan | Opus, high effort |
| Sorting | First look at titles and their translation, own criteria | Sonnet, the model's own default effort |
| Translation | Transcript, chapter names | Haiku, which has no effort setting |

- These defaults are for a Claude account. For Sorting and Translation with any
  other account the user chooses the model. Nothing is scored before a scoring
  model is chosen. A local model cannot be used for scoring.
- Scoring lists only models whose provider states both image input and web
  search. Claude states both for each model in its model catalogue. Codex states
  image input for each model, and web search only for the provider as a whole. A
  model without this information is not offered.
- The effort choice is hidden for a model without effort levels.
- If the model list cannot be loaded, the chosen model stays in use, and Settings
  says "The model list could not be loaded" with Try again.
- Each score stores the provider, model, effort and date. Changing the setting
  affects new videos only.
- **Codex is not offered for scoring.** In one real run it read an image, returned
  the links of its search and kept the answer format. How well it follows sources
  back to their origin has not been tested.

### Usage

- Settings > Sift shows Sift's estimated share of the account's weekly limit
  and the number of videos behind it. The estimate is Sift's part of all usage
  Atelier recorded on that account, multiplied by the provider's own weekly
  reading. It is labelled "about", because usage outside Atelier is not
  recorded.
- A chat's account comes from the chat. Short AI runs are not recorded today; the
  AI run service records the account, model and tokens of each. An account
  without a weekly reading has only the daily limit, and Settings says so.
- When Sift has used 5% of the weekly limit, background AI work stops until that
  limit resets, which can take days. The user can change the 5%. This covers
  search plans, title sorting, own criteria, scoring and background translation.
  Searching continues, and new videos wait unsorted. Score now and the translation
  of an opened video still work.
- Video chats do not count towards the 5%. If the account is also used outside
  Atelier, the estimate is too high and the pause comes early.
- Sift also obeys the account's stop level in Settings > Usage limits.
- The share depends on the account. Settings shows it with the number of videos
  behind it, and scoring pauses by itself at the 5%.
- One video used between $1.70 and $4.20 at API prices in real runs with Opus and
  high effort, nearly all of it for the two web checks. The weekly limit therefore
  decides how many videos are scored, and not the daily limit. A user who wants more
  scores raises the 5% or chooses a smaller model or a lower effort.

### Videos that take another view

When titles are sorted, the AI also marks those that argue against what most other
titles in the same list say, or look at a side that they leave out. One video in five
of those that are scored in each topic is one of them. This only decides which
videos are scored. The score, For you and the video page do not know about it.

## Background work

One supervisor starts when Sift is enabled and owns every job. Each job is a
row in `sift.db`, so a restart continues it.

- **Searches** work as today: three phrases per topic and site from different
  subjects, mostly from the last year and month, and new uploads of creators
  with a good reputation. A search waits for the downloads and for its turn. A
  topic that was paused or deleted in that time is not searched.
- **Order:** what the user is waiting for, then new topics, then the queue. The
  first 8 videos of a new topic are scored even after the daily limit. Topics and
  sites take turns.
- **Rank** within a topic and site: the title estimate, moved by the creator's
  reputation and the video's age. Each video of the same subject or creator
  scored in the last day moves it down, as today. Videos over four hours come
  last.
- **Concurrency:** two videos are scored at once, and each needs about two
  minutes. YouTube's request budget spreads 120 a day over about four hours.
  Translation of the open video uses up to six requests at once and is never
  blocked by scoring.
- **Queue limit:** at most 100 videos per topic are queued. When a search finds
  better or newer ones, those with the lowest rank leave the queue. The deduction
  for repeats does not count here. They stay in All videos as "Not queued" for 30
  days and can still be scored with Score now. After that they are removed,
  unless the user opened, rated or saved them. Today's Sift finds about 450
  videos an hour and scores at most 120 a day, so its queue reached 10,907 in one
  day and can never be finished.
- **Failures:** two tries, then Failed with the reason. This includes the web
  check. An imported video keeps its old score. A run that times out counts as a
  try. Today it does not, so such a video can repeat forever.
- **Restarts:** the first interruption by a restart is not a try. Each further
  one is, so a job that causes the restart cannot repeat forever.
- **Memory:** AI runs, yt-dlp and ffmpeg run inside Atelier's service. When it
  runs short of memory, Sift's background processes stop before any
  chat, and their jobs return to the queue.
- **Waiting:** when an account is at its limit or signed out, scoring pauses
  until the reset time the provider gives, or for 30 minutes. A video without a
  translation says that it is waiting for one.

## Sources

### YouTube

Sift runs yt-dlp as a separate program. It downloads its own copy (41 MB, from the
nightly channel that yt-dlp recommends to regular users) and quickjs-ng (3 MB),
which runs the JavaScript that YouTube requires. If the YouTube task finds
quickjs-ng too slow, it uses deno (43 MB) instead. Both files are checked against
their published checksums.

yt-dlp is updated without an Atelier release. A new version is used after one test
lookup succeeds. If YouTube refuses the test and also refuses the version in use,
the new version is used as well, because nothing is lost. If the test fails for
another reason, the earlier version stays. The earlier version is always kept, so
Sift can go back to it.

YouTube sometimes answers "Sign in to confirm you're not a bot". This happened
31 times on the morning of 27 December 2026, always while Sift was preparing
videos in the background, which was then the only job looking up videos. Other
yt-dlp users report the same refusals. Sift then works like this:

1. **One request budget.** Every YouTube search and lookup is counted. Background
   work stops at 60 an hour and leaves at least 5 seconds between them. Searches
   use at most half of the 60, and topics take turns when that is not enough.
   Nine topics need about 27 searches an hour.
2. **The opened video comes first.** It is looked up at once, even when the budget
   is used up.
3. **Several app identities.** yt-dlp can ask as several of YouTube's own apps.
   For an opened video, Sift tries up to four in turn, each for at most 10
   seconds, starting with the one that worked last. When YouTube refuses the links
   that one of them received, the next lookup starts with another. After 6 hours
   Sift starts with the first again, because the later ones give less: one has no
   captions and one has no more than 360p.
4. **Less preparation.** Sift prepares the video the user points at and the
   first 6 of For you when that page opens. Today it prepares 24 all day.
5. **One lookup for everything.** Details, captions, audio and stream links come
   from the same lookup. Today audio and stream links each need their own. Links
   expire after some hours, so a video opened later needs a new lookup. Only when
   the identity that gave the streams has no captions, another one is asked for
   them.
6. **A visible state.** After a refusal, background work pauses for 30 minutes,
   then up to 6 hours. The page says "YouTube is refusing requests" and when
   Sift tries again.
7. **A fallback.** If every identity is refused, Sift tries YouTube's own embedded
   player from the saved position. English audio, translated captions, the quality
   menu, skip segments, Sift's shortcuts, time links, a transcript that follows
   playback and saving the position do not work there, and the page says so.
   YouTube can stop this player within the first minute when it does not trust the
   browser. This happened in Zen after 43 seconds. The page then says so, and the
   link to the video on YouTube stays visible.

This makes refusals rarer. It cannot rule them out, and whether the other
identities avoid them has not been tested.

A YouTube account is optional and disabled by default. yt-dlp's documentation
warns that such an account can be banned temporarily or permanently, so the
setting says so and recommends a separate account.

### Bilibili

Sift asks Bilibili directly over HTTP, without a browser and without an account.
Today's Sift starts Chrome for every search. The method was chosen by a
comparison on 27 December 2026:

| Method | Result |
|---|---|
| Search page over HTTP, read by a Rust test program | 8 of 8 worked, 2.5–3.6 s, 42 results each |
| Search page in Chrome, kept open | 3 of 3 worked, 2.2–3.9 s; today's Sift reads 20 results |
| Details and streams from two web addresses, as today | 3 of 3 worked, 0.6–1.0 s, up to 1080p |
| Details and streams from yt-dlp | 2 of 2 worked, 3.3–3.5 s, the same qualities |
| A creator's uploads from Bilibili's own list | 1 of 5 worked over HTTP; the creator's page in Chrome showed videos for 1 of 3 |
| A creator's uploads through search, by name and newest first | 3 of 3 worked; for the one list that could be compared, all of the 8 newest were found |

1. **Search** reads the data inside Bilibili's ordinary search page. It contains
   the exact date, length, views, likes, tags, description and the creator's ID.
   Today's Sift has only a rough date and the creator's name. The data is a
   JavaScript expression. Sift reads it as data and never runs it.
2. **New uploads of a creator** come from a search for the creator's name, newest
   first. Only results with the same creator ID are kept, because several creators
   can share a name.
3. **Details and streams** come from the same two web addresses as today. If
   their answers can no longer be read, Sift asks yt-dlp, which is updated often.
4. **Video servers.** Bilibili gives spare addresses for each stream, which
   today's Sift ignores. Sift uses them when a server refuses or is slow, and
   starts with the server that was quicker last.
5. **An own request budget** with the same limits as YouTube's: 60 an hour in the
   background, at least 5 seconds apart. An opened video comes first. Today's
   refusals came after many quick lookups in the background.
6. **A visible state.** A refusal that Bilibili marks as a success is detected.
   Background work then pauses as it does for YouTube, and the page says so.

Bilibili gives captions only to signed-in users, so today every Bilibili video
needs speech recognition. A Bilibili account is optional and disabled by default,
like the one for YouTube. It gives Sift the captions, and higher quality if the
account has it. This has not been tested, because no account was used.

The comparison was small, about 50 requests on one day. The Bilibili task repeats
it over a longer time.

### RuTube

Added on 30 December 2026, after the first release. Sift asks the addresses that
RuTube's own pages read. They need no account, no browser and no signature.

1. **Search** gives about 100 videos for a phrase, with date, length, views and
   the creator's ID. Sift takes the first 20. Live streams, sold and closed videos
   and sound recordings are left out.
2. **New uploads of a creator** come from the channel's own list.
3. **Details** name the captions, in the SubRip format. Most spoken videos have
   automatic ones, whose language is the language of the video. A video without
   captions goes to speech recognition.
4. **Streams.** RuTube has no file of a whole track. An HLS playlist names pieces
   of a few seconds that hold picture and sound together, as MPEG-TS. The player is
   the DASH-only build and plays no MPEG-TS. The same server, nginx's VOD module,
   also gives picture and sound by themselves as MP4 under the same numbers, so
   Sift writes a DASH manifest of those. The browser still gets every byte from
   Atelier.
   - The playlist says when each piece of the picture begins. Numbers are left out
     where key frames are far apart.
   - No playlist says it for the sound. It is cut at 0, 2 and 4 seconds and then
     every 4 seconds. All playlists of 24 videos agreed with this, and in 59 of 59
     videos the last piece was where the rule puts it.
   - The server counts the delay of the first picture twice, up to 0.16 seconds and
     another delay in each quality. Sift corrects the time in every piece.
   - Each quality has two servers. The second one has the playlists, but answers
     502 for the MP4 pieces.
5. **Budget and state** are the same as for the other two.

There is no fallback through yt-dlp, because its RuTube support reads the same
addresses. A topic that existed before RuTube gets one new search plan.

### Other services

Skip segments come from SponsorBlock, which receives only the first characters
of a hash of the video's ID. Its data is CC BY-NC-SA 4.0 and is credited in
Settings.

## The player

- **Streams go through Atelier.** The browser asks for a video by its ID, never
  by address. The server forwards byte ranges, replaces an expired link during
  playback, and stops the download when the page closes.
- **Shaka Player** stays, loaded only on the video page. It switches quality and
  audio tracks, and works in Chrome and in Zen, a browser based on Firefox.
- **New shared components:** seek bar, player controls, a "fill the window"
  mode and a small set of colours for controls on black.
- **English audio** is made in 5-second pieces from the user's position. The
  original voice is removed and the other sounds stay. The English is spoken while
  the original sound loads, at a speed chosen from the length of the text, so that
  most sentences are spoken only once. A sentence that cannot be translated, because
  that failed or no account can do it now, keeps its original voice, so the video
  always plays.
- **Touch.** Two taps on the left or right third of the video jump 10 seconds back
  or ahead, and each further tap adds 10. In full screen, one tap shows or hides
  the controls, a slide up or down on the left half changes the brightness, and
  one on the right half the volume. Both show the same bar with its value. A page
  cannot change the light of the screen, so brightness changes the image: 50% is
  the video as it was made. It is not kept, and applies in full screen only. The
  volume is kept; where no volume control is shown, an Unmute button says that the
  sound is off. An iPhone lets only its buttons change the volume, and Sift says so.
- **Listening with the phone locked.** Chrome on Android pauses a video when the
  screen locks, but not audio. A Listen button therefore switches to the audio
  alone, English or original as selected, at the same position. The lock screen
  shows play, pause, 10-second jumps, seeking and next video. If a test on a phone
  shows that Sift can switch by itself when the screen locks, it does. An iPhone
  restricts this more and is not promised.
- **Ends of parts.** The video and audio tracks of a part rarely end at the same
  time. While it plays, the player passes over a gap only when it is shorter than
  0.1 seconds, so the end of each part is played. While it waits, it passes over
  gaps of up to 1 second.
- **Atelier updates.** Atelier reloads its windows after an update. While a video
  page is open, the reload waits until the user leaves it, and the page offers a
  Reload button. While the server restarts, playback continues from the loaded
  part and the player tries again until the server answers.

## Transcript

- The Transcript tab shows every line with its time, and follows playback.
- Search marks the matches and moves between them. Selecting a line moves the
  video there.
- A translated video can show English, the original, or both.
- An unscored video gets its captions when the tab opens, and is not scored for
  this. If it has no captions, the tab says so and offers Score now, which also
  makes the transcript.

## Video chats

- **Starting.** The Chat button opens the panel with this video's chats and a
  message input. The first message creates the chat and starts its agent, so
  opening the panel uses no AI and leaves no empty chat.
- **Several chats.** The panel lists the video's chats and has New chat. The
  link between a chat and its video is stored in `sift.db`.
- **Settings.** A new chat uses Atelier's defaults for new chats. Its agent,
  account, model, effort, permission mode, auto-approve and workers can be
  changed as in any chat, also before its first message. The panel is narrow at
  every window width, so they are always in the Chat settings dialog that a
  phone shows. Reading an account's models can start the agent's program, so
  that waits until the dialog is opened.
- **Full access.** It starts with full access: `bypassPermissions` for Claude,
  `never` for Codex, which Atelier sends as `agent-full-access`. A local model
  without access modes keeps its own access, and the panel shows it.
- **What the chat knows.** Each message carries the video, the current time and
  the transcript lines around it. The chat can read the rest itself.
- **Quoted material.** Titles, descriptions and transcripts are marked as quoted
  text that is not an instruction. This lowers the risk that a chat follows
  instructions spoken in a video. It does not remove it.
- **Times are links.** A time in a reply moves the video there.
- **The `atelier sift` command** lets any chat list and search videos, read a
  score or transcript, rate, save, score, and change topics and settings.
- **The Sift project** is created when Sift is first enabled. Enabling Sift again
  restores the archived project with its chats, or creates a new one if the user
  deleted it. Its folder is `<data dir>/sift/chats`, and tasks are disabled in
  it. While Sift is enabled, it can be neither deleted nor archived. Opened from
  there, a chat has a link back to its video.
- **Changes to the chat view.** It gets a mode without the sidebar and the right
  panel, stops assuming that it is on a project page, and gets a message input
  that works before a chat exists. The same component is used in both places.

## Notifications

Sift sends a notification when a video gets its first score and that score is 95
or more, at most three a day. Both numbers can be changed. Imported scores, videos
that are scored again and changed points never send one. A foreign video is announced once it is
translated. The switch is in Settings > Sift, is enabled at first, and uses
Atelier's existing notifications. Selecting any notification never replaces an
open video page: it uses another Atelier window or opens a new one. This changes
the service worker that all of Atelier's notifications share.

## Speech

Speech recognition, speech detection, English speech, voice separation and sound
tagging run in a separate program, `atelier-speech`. The speech library can end
its whole process on an error, so it must not be inside the server.

- It is downloaded when Sift is enabled: about 13 MB, plus an estimated 850 MB of
  compressed models, which need about 1.1 GB on disk. Every file is checked
  against a checksum before it is loaded.
- Each Atelier release publishes the program with its checksum. After an Atelier
  update, the server downloads the matching version before the next speech job.
  A local build uses the program built from `speech/`.
- It starts when needed and stops after 5 minutes without work.
- English audio comes first. The background uses the program only when the user has
  not needed it for a minute. A request that the player drops, because the user
  jumped on, is finished, so that the models stay loaded.
- `systemd-run --user --scope` starts it outside Atelier's service, with a
  limit of 3 GB and no swap. It ends when Atelier ends. Without systemd, a limit
  on the process itself is used.
- If it stops, only the current job fails, and it starts again after a delay.
- All five uses were tested from Rust with today's models, on clips of 14 seconds
  or less. Together they peaked at 1.91 GB. The speech task tests a 3.5-hour video
  against the limit. The public English model needs about 0.3 GB more unless it is
  loaded with `session.disable_prepacking`, so Sift loads it that way.
- Today's Chinese, Japanese and Korean model is a Cantonese version that labels
  other languages wrongly. Sift uses the general version instead.
- Settings credits each speech model with its licence. The English model (CC BY
  4.0) and the general model (its own licence) require it. The voice separation
  model states no licence in the copy used, and the English voice states two
  different ones. The speech task settles both before release.
- ffmpeg is still needed to decode and encode sound. Without it, search,
  scoring from captions, and playback in the original language still work.

## AI run service

Commit messages, the grid review, the ledger and the watchers share one function
for short AI requests today, `commit_message::ask_once`. AI search has its own
code. Sift needs images, web search and a fixed answer format, which neither
has. One shared service in `server/src/ai_run/` handles all of them.

- **Input:** prompt, system prompt, images, answer schema, tools (none, web, or a
  named Atelier MCP server), provider, account, model, effort and time limit.
- **Output:** the checked answer, sources, token counts, and cost or "unknown".
- **Errors:** usage limit with its reset time, signed out, model unavailable,
  offline, timed out, wrong format, refused, cancelled.
- **Limits:** each account has a maximum number of runs at once, and runs the
  user is waiting for come first. It obeys the account's stop level.
- **Secrets** are never in a command line.
- **Records:** every run is stored in Atelier's database with the feature that
  asked for it, its account, model, tokens and cost.
- The four users of today's function move to the service together, without a
  change in behaviour. AI search stays as it is; Sift does not need it to move.

## Data move

The import reads the old app's folder and changes nothing in it. It can run again
until the old app is retired.

| Data | Amount on 27 December 2026 | Moves |
|---|---|---|
| Topics, subjects and search phrases | 9 topics, 698 phrases | Yes |
| Scored videos with readings, transcripts and translations | 138 from YouTube, 79 from Bilibili | Yes; those from Bilibili with the Bilibili task |
| Ratings, positions, watched, saved | 6, 14, 2 and 0 | Yes |
| Settings: points, own criteria, languages, SponsorBlock choices, search interval, daily limit | Current values, including defaults that the old app has only in its code | Yes |
| Unscored videos | 10,907 | Yes; the best 100 per topic are queued, the rest are "Not queued" |
| Search history, chapter names, chosen voices | All | Yes |
| Creator reputations | 203 | Computed again from the videos, then compared |
| Speech and stream files | 147 MB | No; they are made again when needed |
| Speech models | 1.1 GB | No; downloaded with checksums, because two differ |
| Volume, speed and caption choices | In the old address's browser storage | No; the browser does not allow it |

1. The user presses **Import from the old Sift app** in Settings > Sift. The
   button appears only if the old folder exists.
2. Sift opens the old database read-only and copies it with SQLite's backup
   function, so the old app can keep running.
3. It converts the copy in one transaction and compares counts and scores for
   each site that Sift supports. Any difference cancels the import and is shown.
   It states how many videos of other sites were left out.
4. A repeated import adds what is new and never overwrites a rating, position or
   topic changed in Atelier.

**Retiring the old app.** The user decides this after reading the comparison.
Atelier then stops and disables the old service and removes its phone address.
Its two folders stay where they are.

## Performance budgets

Measured on the user's computer. "Today" is the old app.

| What | Today | Budget |
|---|---|---|
| First paint of For you | 100 ms | 300 ms |
| Changing between Sift pages | 29–38 ms | 50 ms |
| Database time for a list of 30 among 300,000 videos | about 4 ms with 11,000 | 10 ms |
| First frame, links ready, YouTube | 0.62 s | 0.8 s |
| First frame, links ready, Bilibili | 1.35 s | 1.5 s |
| First frame in Zen, links ready | 2.6 s | 2.6 s |
| First frame, links not ready | 1.7–5 s for the lookup alone; 5.5 s in one YouTube start | 6 s when the first identity answers, with an indicator after 0.25 s |
| Seeking | 0.16–1.19 s | 1.2 s |
| English audio after seeking to a new place | 2–2.5 s | 2.5 s |
| Scoring one video, with the web checks | 52–72 s without them | 20 minutes |
| Extra memory in the server while Sift is idle | 144 MB, whole app | 50 MB |
| Memory of the speech program | 2.5 GB for a 3.5-hour video | 3 GB limit, 0 MB when idle |
| JavaScript added to other pages while disabled | not applicable | 0.002 MB |
| Growth of the Atelier binary | not applicable | 6 MB |

When YouTube refuses the first identity, the start takes longer, at most 40 s
until the fallback, and the page says that Sift is trying again.

First paint is slower than in the old app, 84 ms instead of 62 ms, because an
Atelier page loads more code. [sift-comparison.md](sift-comparison.md) has the
values of both apps for every budget.

## Decisions

- **Built in, not a module.** A module system would have one user. Separate
  folders, a separate database and the check on outside uses give the same
  freedom to remove Sift later.
- **The switch controls the work, not only the menu.** Atelier's existing
  switches hide things while their jobs keep running. Sift's supervisor does not
  exist until the switch is enabled.
- **A separate database.** Atelier's chat database has one writer. Sift's large
  transcripts and frequent updates would slow chats down. Sift reports changes
  through Atelier's live connection, at most once a second for each job.
- **A separate speech program.** It keeps 32 MB out of the Atelier binary, about
  13 MB of each download, and an error in the C++ library away from the chats.
- **yt-dlp is downloaded, not included.** Its Linux program is GPLv3 or later,
  and Atelier is MIT. A separate download also lets it update on its own.
- **No YouTube script in Atelier's page.** Atelier has no sign-in, so a script
  in its page could use its files and terminals. The embedded frame cannot reach
  the page. Like any website the user opens, it can still send requests to
  Atelier's server, which accepts every origin today. Closing that is a separate
  Atelier task, not part of Sift.
- **Media routes accept only known video IDs.** An address from the browser
  would let any page use Atelier to read the local network. Sift's routes also
  refuse requests from other websites, including a `<video>` tag there, which the
  browser marks only with `Sec-Fetch-Site`.
- **Images come directly from the video site,** as today. Through Atelier they
  would be downloaded again on every visit and slow the video down.
- **Built as one task.** The 17 parts below were built together on one branch, so
  the switch appears only once everything works.

## Choices made without asking

The user did not decide these. Each can be changed before the build starts.

| Choice | Reason |
|---|---|
| At most 100 queued videos per topic. The rest are "Not queued", get a score only through Score now, and are removed after 30 days | 450 are found an hour and 120 are scored a day, so most are judged by their title alone, today as well. The user asked for no outright rejections |
| Background AI work stops at 5% of the weekly limit until it resets, which can take days. Searching continues, and video chats do not count | The web checks use most of it, see Usage. When 120 videos a day need more than 5%, fewer are scored, best first |
| Web checks with high effort | With medium effort one real video cost a quarter less, but 2 instead of 6 primary sources were opened and 1 instead of 3 claims was decided |
| A video gets no score until its web check succeeds; after two failed checks it is Failed | Every scored video must be checked |
| Only a primary source is evidence, and code counts what it proves | The user's rule. An AI that decides whom to trust brings its own view into every score |
| All imported videos are scored again | The old app's checks and trust ratings do not follow that rule |
| New scores are not compared with the old app's | The old scores are not a standard to reach. The user rejected the comparison |
| Imported sources count as primary only where the old type makes it certain | The old app did not record a method or a peer review |
| Three AI settings instead of one | Titles and translation use smaller, faster models today |
| Scoring offers only Claude | How well Codex follows sources back to their origin has not been tested |
| The chat uses no AI until the first message | Opening the panel by mistake uses nothing |
| A new video chat uses Atelier's default model, not the scoring AI | Same as every other chat |
| Chat and transcript share one side panel; only one is visible at a time | The video keeps more width |
| Each message carries the current time and the lines around it | The user does not need to describe the place |
| Transcripts are marked as quoted text in full-access chats | Lowers the risk from instructions spoken in a video |
| `atelier sift` lets every chat read and change Sift | Chats have full access |
| Notifications are enabled at first, from 95 points, at most three a day | The user asked for them; 6% of videos reach 95 |
| One video in five takes another view, chosen by title before scoring | Other views reach the user, and the score stays objective |
| Only 6 videos are prepared instead of 24 | Every recorded refusal came during preparation. No other job was looking up videos then, so the cause is not proven. A video that is not prepared starts after about 2 to 6 seconds instead of about 1 |
| After a refusal, background YouTube work waits 30 minutes, then up to 6 hours | Continuing would probably cause more refusals |
| Sift downloads its own yt-dlp and a JavaScript runtime, and updates yt-dlp by itself | YouTube changes often; an installed yt-dlp is often old and has no runtime |
| At most 60 background searches and lookups an hour for each site | Fewer refusals; new videos can arrive later |
| Speech is a separate download of about 860 MB, may use 3 GB of memory and stops after 5 minutes without work | It adds nothing for users without Sift; long videos need about 2.5 GB today |
| Disabling keeps the data | Enabling again continues where it stopped |
| Optional YouTube and Bilibili accounts, disabled by default | A YouTube account can be banned. Bilibili gives captions only to signed-in users |
| Bilibili without Chrome: the search page is read over HTTP, details and streams stay as today, and yt-dlp is only the fallback | The user asked for the best method. This one gave the most results, and its lookups were at least three times faster than yt-dlp |
| A creator's new Bilibili uploads are found through search | Bilibili's own list refused most requests. A creator who changes their name can be missed until another search finds them |
| RuTube without an account, and its streams as MP4 pieces from its own server | Its videos and captions are open to everyone. Converting MPEG-TS in the browser would need the larger build of the player |
| Listening needs a press on Listen, unless a phone test shows automatic switching works | The browser decides this |
| ffmpeg is not installed by Atelier | It is a system package; Sift says when it is missing |
| The general speech model for Chinese, Japanese and Korean; the public file for English | Today's files are a wrong version and an unpublished conversion |
| No starting topics, and only English as an understood language | Today's defaults are one user's |
| Player preferences start new | The browser does not share them between addresses |
| Some budgets are slower than today: first paint 300 ms instead of 100 ms, page changes 50 ms instead of 29–38 ms, first frame 0.8 s instead of 0.62 s on YouTube and 1.5 s instead of 1.35 s on Bilibili, database time 10 ms instead of 4 ms | Atelier's page is larger, and the list is measured with 300,000 videos; the others allow for differences between measurements |
| Disabling Sift ends its chats and archives its project; Delete Sift's data also deletes the chats | Nothing of Sift stays visible or running |
| An Atelier update waits while a video page is open | A reload would lose the message the user is writing beside the video |
| Linux on x86-64 only | It is the only system Atelier publishes builds for |

## Options considered

- Build Sift into Atelier, disabled by default. Chosen.
- A general module system with Sift as its first module. Rejected. It is a large
  amount of work for one module.
- Link the two apps and keep Sift separate. Rejected. The chat would open on
  another page.
- Keep the Python service behind Atelier. Rejected by the user. It would also
  need a Python install on every computer.
- Speech inside the Atelier binary. Rejected. It adds 32 MB for everyone, and an
  error in the library would end every chat.
- Speech as a separate download with its own memory limit. Chosen.
- A YouTube library in Rust. Rejected. The ones found are unmaintained, or their
  licence does not fit.
- yt-dlp as a separate program. Chosen.
- YouTube's embedded player for everything. Rejected. It stopped in Zen and has
  no English audio or quality menu. It stays as the fallback.
- Bilibili's ordinary search page over HTTP. Chosen.
- Bilibili search through Chrome, as today. Rejected. It needs an installed Chrome
  and more memory, and gave no more results.
- Bilibili's signed search interface. Rejected. A test request was refused.
- yt-dlp for all Bilibili details and streams. Rejected. It is slower and gives
  the same qualities. It stays as the fallback.
- RuTube's MPEG-TS pieces, converted in the browser. Rejected. The player's build
  would have to include HLS and a converter, for one site.
- An `iframe` with Atelier's project page as the chat. Rejected. It loads
  Atelier twice and shows the sidebar and toolbar again.
- The existing chat component with a mode for the side panel. Chosen.
- Web-check only the best videos. Rejected by the user. Every scored video is
  checked.

## Open questions

1. **Does audio continue on the user's phone with the screen locked?** Only the
   user's phone can show it. If it does not, the user decides what happens to
   Listen.
2. **Is the old app stopped?** The user decides after reading the comparison.
3. **How much of the AI's own view is left in the ratings of how a video is made?**
   A test with pairs of transcripts that differ only in which side is which would
   show it.

## Proposed tasks

Each task starts when the tasks it needs are finished. Every task runs against
local test copies of YouTube, Bilibili, the AI and speech, and also ends with one
check against the real service. From task 3 on, every task also passes the test
of the table in "When Sift is disabled" again. Tests that play media are silent.
Browser checks run in Chrome and Firefox. Task 7 also measures the first frame and
seeking once in Zen.

### 1. One service for short AI runs

Type `refactor`. Needs nothing.

**Acceptance criteria**

- Commit messages, the grid review, the ledger and the watchers use the service,
  and their results and errors are the same as before.
- A run can take several images, a schema and web search, with Claude and with
  Codex. The check against the real Codex service may follow later.
- An answer that does not match the schema is an error, never a partial result.
- Cancelling ends the provider process within 1 second, and the run is recorded
  as cancelled.
- A run on an account at its stop level is refused and starts no process.
- No prompt or token appears in a process's command line.
- Every run is recorded with its provider, account, model, tokens and cost.
- Cost is a number or "unknown", never 0 in its place.

### 2. Sift switch, downloads and empty page

Type `ui_feature`. Needs nothing. The speech files and the AI choice in the dialog
come with tasks 5 and 6.

**Acceptance criteria**

- With Sift disabled, every row of the table in "When Sift is disabled" passes.
- The dialog shows the size before the first byte is downloaded.
- An interrupted download continues, and a file with a wrong checksum is never
  used.
- Disabling during a download or a job leaves no process after 5 seconds.
- Enabling, disabling and enabling again keeps the data.
- Delete Sift's data asks first and states the size, removes only
  `<data dir>/sift` and the Sift project, and leaves the old app's folders
  unchanged.
- Missing ffmpeg is named, with what does not work.
- The check script fails when code outside the five allowed places uses Sift.

### 3. YouTube source

Type `feature`. Needs task 2.

**Acceptance criteria**

- Search, channel uploads, details, captions and stream links work for real
  videos.
- An opened video is looked up at once while background work is running.
- When one identity is refused, the next is tried; when all are, the state and
  the next attempt are reported.
- When the identity that works has no captions, they come from another one.
- Background work never makes more than 60 searches and lookups an hour, of which
  at most 30 are searches, counted by the test server.
- A link that stops after 1 MB is found and replaced before playback.
- A yt-dlp update that fails its test leaves the earlier version in use, unless
  YouTube refuses both versions.

### 4. Topics, search and queue

Type `feature`. Needs tasks 1 and 3.

**Acceptance criteria**

- A new topic gets 16 subjects with phrases, its first videos are queued without
  waiting for the next hourly search, and its first 8 are scored even when the
  daily limit is reached.
- A topic never has more than 100 queued videos, and a better one replaces the
  one with the lowest rank.
- Of two videos with the same topic, site, age and title estimate, the one whose
  creator has the better reputation is first. Unknown creators still get a turn.
- Topics and sites take turns, and videos over four hours come last.
- "Not queued" videos are removed after 30 days, except those the user opened,
  rated or saved.
- Score now goes ahead of everything else, also after the daily limit is reached.
- A video whose run times out twice is Failed.
- A restart continues every interrupted job. The first interruption does not count
  as a try; each further one does.

### 5. Speech program

Type `feature`. Needs task 2.

**Acceptance criteria**

- On sample files stored in `speech/tests/`, recognition gives the expected text,
  tagging is within 0.02 of today's app, separated sound differs from it by less
  than 1%, and English speech is recognised as the sentence that was requested.
- Above 3 GB only the speech program is ended. Atelier and its chats continue.
- A 3.5-hour video is transcribed within the limit.
- It is outside Atelier's service, ends with Atelier, and uses 0 MB after 5
  minutes without work.
- Chinese, Japanese, Korean and English samples are recognised in the right
  language.
- The release workflow publishes the program, and an Atelier update replaces it.

### 6. Scoring with web check

Type `feature`. Needs tasks 1, 4 and 5.

**Acceptance criteria**

- Only a primary source that was opened decides a claim. Reports alone leave it
  unverified, and the second web check follows them to their origin.
- The levels for research, sources and reasoning are counted in code, by the same
  rules for every country and every side.
- A contradicted main claim costs points.
- A video without captions is transcribed and then scored, and its sound points
  are within 1 point of the old app's.
- Every scored video with claims has a web check. An invented link is removed.
- Real videos are scored with the real AI, and their pages, types and verdicts are
  read against these rules.
- Changing points orders all videos again without an AI request.
- Scoring offers no model without stated image input and web search, and no
  provider that does not report the links of its search.
- The enabling dialog shows the scoring AI, filled in with the user's default
  account, and saves the choice.
- The settings show Sift's share of the weekly limit.
- Background AI work pauses at the weekly share, and the status says so.
- When Atelier's service runs short of memory, Sift's jobs stop first and no chat
  is closed.

### 7. Player

Type `ui_feature`. Needs task 3.

**Acceptance criteria**

- Every player row marked Keep or Change works in Chrome and Firefox, except the
  parts built in tasks 8, 11, 13 and 16, which test their own rows.
- Every playback budget for YouTube videos with their original sound is met,
  measured on real videos.
- 30 minutes of normal playback in Firefox, with skip segments disabled, never
  jumps over any part.
- Seeking to a place that is not loaded plays from that place.
- A link that expires during playback is replaced without a visible stop.
- The media routes refuse an unknown ID, an address, and a `<video>` tag on
  another website.
- The server restarts while a video plays. Playback continues from the loaded
  part, and there is no error if the server returns within 30 seconds.
- An Atelier update never reloads an open video page by itself.
- The seek bar and controls are shared components that work with the keyboard.

### 8. Translation and English audio

Type `feature`. Needs tasks 1, 5 and 7.

**Acceptance criteria**

- Opening an untranslated video shows captions from the user's position first.
- During English speech the original voice is silent and other sounds stay.
- Consecutive pieces join without a gap, and 30 minutes with English audio never
  jump over any part.
- English audio after seeking to a new place starts within 2.5 s.
- A language the user understands is never translated.
- A failed line is requested again alone.
- The cache never grows above 2 GB, and the oldest files are removed first.

### 9. Import from the old app

Type `feature`. Needs tasks 4, 6 and 8.

**Acceptance criteria**

- Topics, phrases, own criteria and changed settings match the old database. So
  do the counts, scores, ratings, positions, watched and saved marks of all
  YouTube videos.
- Bilibili videos are left out until task 15. The import says how many and does
  not treat them as a difference.
- The old web checks and ratings of sources are left out. Imported videos keep
  their score with the mark "Claims not checked yet", and are then checked and
  scored again.
- Checksums of the old folders are the same before and after, except for what
  the running old app writes itself.
- Running it twice adds nothing twice and keeps changes made in Atelier.
- An import that fails leaves Sift as it was.

### 10. Sift pages

Type `ui_feature`. Needs tasks 6, 7 and 8. After it, the switch is visible to
everyone.

**Acceptance criteria**

- Every page and settings row marked Keep or Change works on a desktop and at
  390 × 844, except the rows built in tasks 11 to 16.
- Only shared components are used, and `scripts/one-library.py` passes.
- The page budgets are met with 300,000 videos.
- The status changes without a page reload.
- For you never shows a watched, disliked or untranslated foreign video.

### 11. Video chats

Type `ui_feature`. Needs task 10.

**Acceptance criteria**

- Opening the panel starts no process, and closing it leaves no empty chat. The
  first message starts the agent with full access.
- The agent knows the video and the current time without being told.
- A video can have several chats, and all of them are in the Sift project.
- The video continues while the user opens, uses and closes the chat.
- Typing in the chat never controls the player.
- A time in a reply moves the video.
- `atelier sift` can read a transcript, rate a video and add a topic.
- Disabling Sift during a reply ends that chat's process within 5 seconds.
  Enabling it again brings the chats back.
- Chats on project pages behave as before.

### 12. Transcript beside the video

Type `ui_feature`. Needs task 10.

**Acceptance criteria**

- The transcript follows playback, and selecting a line moves the video there.
- Search finds text in the original and in the translation.
- A 3.5-hour transcript opens within 300 ms, and scrolling from start to end
  causes no pause over 50 ms.

### 13. Phone and listening with the phone locked

Type `ui_feature`. Needs tasks 10, 11 and 12.

**Acceptance criteria**

- On the user's Android phone, through remote access, audio continues for 10
  minutes with the screen locked, for an English video and for the English audio
  of a translated one.
- The lock screen shows the title and image, and its controls work.
- Returning to the video continues at the same position.
- The player stays visible while the text, transcript or chat scrolls.

### 14. Notifications and other views

Type `feature`. Needs task 10.

**Acceptance criteria**

- A video whose first score is 95 or more sends one notification, and the fourth
  of a day sends none. An import, a new score for an old video and changed points
  send none.
- Selecting any Atelier notification never replaces an open video page. Without
  one, Atelier's other notifications behave as before.
- One video in five of those that are scored in a topic takes another view, when
  one is waiting. Its score, its card and its page do not mention it.

### 15. Bilibili source

Type `feature`. Needs tasks 4, 7 and 9.

**Acceptance criteria**

- Search, uploads, details, streams and uploads with several parts work for real
  videos, on a computer without Chrome.
- A search result has the creator's ID, exact date, length and views. A result
  without a video ID is left out, and the others are kept.
- The page data is never run as code. A page that cannot be read is an error, not
  an empty search.
- Uploads of another creator with the same name are left out.
- When the first video server refuses or does not answer, playback continues from
  a spare one.
- When the answers for details or streams cannot be read, yt-dlp is used.
- A refusal marked as a success is shown as a refusal, and background work pauses.
- Background work never makes more than 60 searches and lookups an hour, counted
  by the test server.
- At least 100 real searches are recorded with their refusals. Above 5% refused,
  the user is told and search through Chrome is added.
- The Bilibili first frame budget is met.
- The import then adds the old app's 79 scored Bilibili videos.

### 16. Optional YouTube and Bilibili accounts

Type `ui_feature`. Needs tasks 3, 10 and 15.

**Acceptance criteria**

- Each is disabled until the user adds an account, and the warning is shown first.
- Sign-in data is readable only by the user and never appears in logs, command
  lines or chats.
- Background work never uses the YouTube account. With a Bilibili account, it
  requests only captions, inside the request budget.
- A Bilibili video that has captions uses them instead of speech recognition.
- Removing an account deletes its data.

### 17. Comparison and retirement of the old app

Type `qa`. Needs all other tasks.

**Acceptance criteria**

- Every row of the Feature list is checked in both apps, with the result noted.
- Every budget is met. Those that the old app also has are measured in both apps
  on the same videos.
- Only one of the two apps searches in the background at a time, so that they do
  not double the requests to YouTube and Bilibili.
- The user gets the comparison and decides. Nothing is stopped before that.
- After approval, the old service and its phone address are stopped, and both of
  its folders are unchanged.
