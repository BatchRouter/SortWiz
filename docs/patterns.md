# Patterns

A pattern says which folders and which name a file gets. Open the pencil next to a kind to write one. The preview shows the result at once, and a pattern with a mistake moves nothing.

| Write | What it does |
| --- | --- |
| `{year}` | Puts in a fact about the file |
| `{album artist\|artist}` | Takes the first one that is known |
| `{artist\|"Unknown artist"}` | Uses the text in quotes when nothing is known |
| `[ ({year})]` | Leaves out everything in the brackets when a fact in it is not known |
| `/` | Starts a new folder |

A file stays where it is when a fact outside of brackets is not known and there is no text in quotes. The Staying tab lists these files with the reason.

## Examples

| Pattern | Result |
| --- | --- |
| `Photos/{year}/{event\|date}` | `Photos/2024/2024-07-12 Gothenburg` |
| `Music/{album artist\|artist\|"Unknown artist"}/{album}` | `Music/Robyn/Honey` |
| `{track} {title}` | `03 Because It's in the Music` |
| `Series/{series}/Season {season}` | `Series/The Good Show/Season 01` |

## Facts

| Fact | Example or meaning |
| --- | --- |
| `{name}` | The name it has now |
| `{ending}` | jpg, pdf, mp3 |
| `{type}` | Photos, Music, Documents |
| `{folder}` | The folder it is in now |
| `{number}` | 001, 002, 003 in each folder |
| `{year}` | 2024 |
| `{month}` | 07 |
| `{month name}` | July |
| `{day}` | 12 |
| `{weekday}` | Friday |
| `{date}` | 2024-07-12 |
| `{time}` | 15.30.12 |
| `{event}` | 2024-07-12 Gothenburg |
| `{city}` | Gothenburg |
| `{region}` | Vaestra Goetaland |
| `{country}` | Sweden |
| `{camera}` | Canon EOS R6 |
| `{artist}` | Robyn |
| `{album artist}` | The artist of the whole album |
| `{album}` | Honey |
| `{title}` | The title inside the file |
| `{track}` | 03 |
| `{disc}` | Only when there are several |
| `{genre}` | Pop |
| `{series}` | The Good Show |
| `{season}` | 01 |
| `{episode}` | 02 |
| `{episode title}` | The title of the episode |
| `{film}` | The title of the film |
| `{film year}` | 2019 |
| `{document type}` | Invoices, Receipts, Contracts |
| `{author}` | Who wrote it |

## Names that work everywhere

A `/` inside a title does not make a folder, it becomes `-`. SortWiz takes out characters that Windows, macOS or Linux do not allow, and shortens very long names, so a sorted folder also fits on a USB stick.

A Windows device name gets a leading underscore on every system. For example, `ConOut$.txt` becomes `_ConOut$.txt`.
