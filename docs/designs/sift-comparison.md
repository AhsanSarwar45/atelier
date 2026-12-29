# Sift: the old app and Atelier side by side

Both apps ran on the same computer on 28 December 2026, each with its own copy of
the same database of 17,786 videos, of which 338 are scored. The old app itself
kept running and was not touched.

The rows are those of the Feature list in [sift.md](sift.md). A script used both
apps in Chrome 137 at 1440×900, and at 390×844 for the phone. Rows that no browser
can show in a minute name the test that covers them.

## Result

- Every row works in Atelier as the Feature list says. The column "Old app" says
  what the old app does.
- Every budget is met by the median.
- The slowest single values are above the budget in both apps: English audio took up
  to 3.2 s (old app 3.8 s), seeking on Bilibili up to 1.6 s (old app 2.0 s).
- The 338 scores move over the same. Two of them differ by 0.2 and 0.3 points, because
  the old app takes the age of a video in local time and Sift in UTC.
- Title, verdict, summary, claims, names of sources, sections, viewpoint, speaker,
  AI-writing evidence and points of the 338 videos are the same.
- The old app's claim checks and its ratings of whom to trust do not move over, on
  purpose. Sift checks these videos again by its own rules, see Scoring.
- Dropped rows, as decided: three topics on first start, the phone address, the
  separate installable app and the interface stored for offline start.

## What is better in Atelier

- The first frame of a video that was never opened: 2.6 s instead of 4.2 s on
  YouTube, 1.2 s instead of 2.2 s on Bilibili.
- Changing pages takes 13 ms instead of 49 ms.
- After use, the server holds 98 MB instead of 1,602 MB. The speech models run in a
  program of their own that ends when it is not needed.
- YouTube's scripts run in a frame of their own and not in the page.

## What is slower in Atelier

- The first frame of a Bilibili video whose links are ready: 0.98 s instead of 0.56 s.
- For you appears after 84 ms instead of 62 ms.

Both are within their budgets.

## Budgets

Medians. "Links ready" means that the pointer was on the link for 9 seconds before
the click.

| What | Budget | Old app | In Atelier |
|---|---|---|---|
| First paint of For you | 300 ms | 62 ms | 84 ms |
| Changing between pages | 50 ms | 49 ms | 13 ms |
| Database time for a list of 30 among 300,000 videos | 10 ms | not possible to measure separately; a whole request among 17,786 videos takes 13.1 ms | at most 6.3 ms; a whole request among 17,786 videos takes 6.2 ms |
| First frame, links ready, YouTube, 4 videos | 0.8 s | 0.14 s | 0.17 s |
| First frame, links ready, Bilibili, 4 videos | 1.5 s | 0.56 s | 0.98 s |
| First frame in Zen, links ready | 2.6 s | 2.6 s, from the design | 1.21 s |
| First frame, links not ready, YouTube, 5 videos | 6 s | 4.23 s | 2.59 s |
| First frame, links not ready, Bilibili, 5 videos | 6 s | 2.16 s | 1.23 s |
| Seeking, YouTube, 12 jumps | 1.2 s | 0.12 s | 0.09 s |
| Seeking, Bilibili, 12 jumps | 1.2 s | 0.27 s | 0.38 s |
| English audio after seeking, 3 videos, 12 jumps | 2.5 s | 1.64 s | 1.60 s |
| Scoring one video, with the web checks | 20 minutes | 52–72 s, from the design, without a web check | 7.6 min, 4.7 to 10.4 min |
| Extra memory in the server while Sift is idle | 50 MB | 109 MB, whole app | 10.5 MB |
| Memory of the speech program | 3 GB, 0 MB when idle | 2.5 GB, never freed | 2.9 GB for a 3.5-hour video, 0 MB when idle |
| JavaScript added to other pages while disabled | 0.002 MB | not applicable | 0.0009 MB |
| Growth of the Atelier binary | 6 MB | not applicable | 4.2 MB |

English audio needs the processor. While other programs kept all 16 cores busy, the
median of one video was 6.2 s in Atelier, which is above the budget. On the quieter
computer it was 1.4 s for the same video.

Further measurements of Sift are in [sift-measurements.json](sift-measurements.json).

## Scoring

The scores of the two apps are not compared, because the old app's scores are not a
standard. Its AI decided whom to trust, and rated 31 news sources as "strong". Sift
counts only primary sources, by fixed rules in code, and follows a report to the data
behind it. The rules are under "What counts as evidence" in [sift.md](sift.md), and the
real videos read against them are the entry `scoring` of
[sift-measurements.json](sift-measurements.json).

## Features

"Same" means that both apps showed the same content for the same videos.

| Feature | Old app | In Atelier |
|---|---|---|
| **Frame** | Five sections | The same five sections |
| Own header, home link and hash addresses | Own header, addresses such as `#/all` | Own top bar with Back, search, status, Terminal and Settings; on a phone the sections are at the lower edge; `/sift` and `/sift/video?id=` |
| Icons with labels and tooltips | Shown | Shown |
| Toast messages | "Settings saved" | "Removed from For you" with Undo |
| Theme follows the system | Light and dark | Follows Atelier's theme |
| Status badge: scoring, searching, paused, limit reached | Asks every 5 seconds | A change shows after 26 ms without a reload; a click shows the reason and the counts |
| Page titles | Section or video title | Same |
| Going back restores the scroll position | Same position | Same position |
| A visited page draws at once from memory, then updates | 9 to 17 ms | 27 to 74 ms |
| Page errors with a reason and Try again | "The database is locked", Try again | Same |
| **For you:** only scored, unwatched, not disliked videos, foreign ones once translated | Holds for all 100 videos | Holds for the same 100 videos |
| Order by score with variety across creators, viewpoints, subjects and titles | The first 20 videos are from 20 creators and 7 topics | Same order. Videos with the same score of 100 can change places: the old app has no rule for them |
| Places for videos that take another view | None | One in five of the videos that are scored in a topic. The score and For you do not know about it |
| Large first video, smaller rows below | Images 593 and 232 pixels wide | 855 and 414 pixels wide |
| Topic and date filters | Forgotten after a reload | Same results; kept after a reload |
| Empty states | "No results" | "No results" with Clear filters |
| **Video card:** thumbnail, duration, resume bar, title, creator, age, views | Shown | Shown; images come directly from the video site |
| Score, score bar and icons for what changed it | A bar and icons | A ring of one size on every card, and icons |
| Titles stay in their language when the user understands it | Same | Same |
| Original title below the English title | Same | Same |
| Like, dislike and save without opening the video | Not possible | Saved, removed again, disliked and undone on the card |
| 30 videos at a time while scrolling | 30, then 60 | 30 at a time; only about 20 cards stay in the page |
| **All videos:** search and sort by score, date and time added | 17,786 videos, 1,252 and 2,077 for two words | The same numbers and order; videos of the same day can change places |
| Scored videos and the whole queue in one list | One list | Filters for Scored, Queued, Failed and Not queued |
| **Library:** Saved, Continue watching, Watched | Three lists | The same videos. One of 25 in Continue watching differs, because it was played in only one copy |
| **Creators:** list, search, sort, reputation, creator page | 282 creators, average 63 | Same. A creator with two names has the latest one |
| **Topics:** add, pause, edit, delete, view subjects and phrases | All work | All work; a question comes before deleting |
| Search now | Searches both sites | Searches both sites |
| The first 8 videos of a new topic are scored even after the daily limit | 8 of 12, by the old code on a copy | Test `a_new_topic_starts_at_once` |
| New uploads of creators with a good reputation are looked up | 4 creators, the same day only once, by the old code on a copy | Test `new_uploads_of_a_good_creator_are_found` |
| Three topics created on first start | Created | Dropped: an empty list with Add topic |
| Unlimited queue of unscored videos | 17,445 queued | 100 queued in each of 9 topics; 16,545 kept without a place in the queue |
| **Video page:** video over the full width, two columns below | Video 1140 pixels wide | 1216 pixels wide, with tabs in the left column |
| Like, dislike, save, watched, open on the site | All work; the video leaves For you | Same |
| Score now | Moves to the front of the queue | Same |
| Creator reputation badge | 72, from 2 videos | Same |
| Score breakdown by criterion, with reasons | All criteria with points | The same points with reasons, in the Score tab |
| Verdict and summary | Shown | Same |
| Sections with relevance, or the uploader's chapters | 10 sections, 1 most relevant, 2 minor | Same |
| Claims with web check, verdict and links | 6 claims, 6 checks, 10 links | The same claims, also marked on the seek bar and shown in the video. The check is new: each link has its type, and only primary sources decide |
| Who speaks in the video and who funds them | Shown when known | Same |
| Viewpoint note, marked as not part of the score | Shown | Same |
| Source list with trust and use | 2 sources | The same sources with their type, origin and who is behind them, without a rating of trust |
| Sound report with places to listen | Loudness, effects per minute, 5 places | The same values; places close to each other are joined |
| AI-writing evidence with quotes | 4 quotes | Same |
| Up next: six videos, no autoplay | 6 | 6 |
| Transcript view | None | Searchable transcript beside the video |
| Chat about the video | None | Chat that gets the video and the current time |
| **Translation** starts when a foreign video is opened, ahead of the queue | "Translating to English…" | Same; without an account it says why it waits, and the video plays |
| Translation progress, and Try again after a failure | Works | Works, with the reason |
| **Player:** autostart, resume, position saved every 10 seconds | Every 10 seconds and when leaving | Same |
| Watched at 90% | Not at 88%, but just after 90% | Same |
| Speed from 0.25 to 4 with preserved pitch | Works | Same |
| Quality menu with Auto | Auto, 240p to 1080p | Auto, 144p to 1080p |
| English or original audio | V changes it while the video plays | Same |
| English voice that matches the speaker's pitch | Female or male | The same choice in 8 of 8 videos |
| Captions, translated or original | Shown | The same words at 3 places |
| SponsorBlock with skip, show or off, and undo | 407.75 s to 415.9 s, Undo works | Same |
| Seek bar with chapter marks, segments and a label | Time and section | Same |
| Current chapter beside the time | Shown; Shift and → goes to the next | Same |
| Theater and full screen | Both | Both |
| Picture-in-picture | Works | Works |
| Volume and mute | Kept after a reload | Same |
| Two taps on a side of the video jump 10 seconds | Opens full screen instead | Jumps 10 seconds |
| Slides for brightness and volume in full screen | None | Right half changes the volume, left half the brightness |
| Media keys and lock-screen controls | Title, image, back and ahead | Also play, pause, seeking, next video and the position |
| Listening with the phone locked | None | The sound plays without the video, and the video continues at the same place. The test on a real phone is separate |
| Errors with a reason, Retry and a link to the site at the same time | "Shaka Error 1001" | "Bilibili is refusing requests." |
| Loading indicator after 0.25 seconds | After 0.29 s | After 0.34 s |
| YouTube's own player as a fallback | Plays; 2 YouTube scripts in the page | Plays; no YouTube script in the page |
| Bilibili uploads with several parts as one timeline | One timeline of 3,504 s | Same |
| About 25 keyboard shortcuts and their list | 21 entries | The same keys, and Home and End |
| **Settings:** points for 15 criteria, with Reset | Changed and reset | Same |
| Up to 20 own criteria, with 12 suggestions | Added and deleted | Same |
| Search interval, daily limit, pause | 120 videos a day | Same |
| Scoring model and Claude account | Claude only | Provider, account, model and effort |
| Languages the user understands | Four languages | The same four after the import |
| SponsorBlock categories | 8 categories | The same 8 with the same choices |
| Phone address and QR code | In Settings | Dropped: Atelier's remote access |
| **Phone layout** with a fixed player | The video stays at the top | Same, below the top bar |
| Separate installable app | Installable | Dropped: Atelier is installable |
| Interface stored for offline start | Opens, but shows no videos | Dropped |
| Reload when a new version is installed | A list reloads, a playing video does not | Test "an update waits while a video page is open" |
| Notifications | None | From a score of 95, at most 3 a day |
