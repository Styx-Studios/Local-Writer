# Installing spelling dictionaries

English, Portuguese and Spanish spelling work out of the box: Local Writer comes with an English
word list, VERO for Brazilian Portuguese and RLA-ES for Spanish, and puts the last two in its own
dictionaries folder (`%APPDATA%\LocalWriter\dictionaries` on Windows) when it starts. Polish,
Russian, Czech, Italian, Croatian, Turkish and Indonesian spelling need a standard **Hunspell**
dictionary (an `.aff` and a `.dic` file) installed, which Local Writer reads at runtime. Without one,
the language isn't checked. The status bar, Review › Language and the Language dialog then show it
with **(no dictionary)**, for example *Polski (no dictionary)*; a language Local Writer has no
proofing for shows **(not checked)**.

If a dictionary is installed but can't be read (an unsupported `SET` encoding, a file over the
size limit, a parse error), the language isn't checked either, and the status bar shows
**(dictionary unreadable)** instead. Its tooltip gives the `.dic` file and the reason, and
**File › Settings › Proofing** lists the same reason next to the file.

Dictionaries of your own always win. Files already in the folder are never replaced, except one of
ours that was cut short (a full disk, a power cut), which is written again; and an `.aff` of yours is
never paired with a `.dic` of ours.

Install a dictionary once, restart Local Writer (or choose its folder in Settings, which takes effect
at once), and the language is checked as you type. A big dictionary is read in the background: the
underlines show up a moment after the text.

## Which files each language needs

Local Writer looks for the first of these file names (each name means a `<name>.aff` and
`<name>.dic` pair in the same folder):

| Language | File names | Common source |
|---|---|---|
| Polish | `pl_PL`, `pl-PL`, `pl` | SJP.PL |
| Russian | `ru_RU`, `ru-RU`, `ru` | LibreOffice `dict-ru` |
| Portuguese (Brazil and Portugal) | `pt_BR`, `pt-BR`, `pt` | VERO (LibreOffice `dict-pt-BR`) |
| Czech | `cs_CZ`, `cs-CZ`, `cs` | LibreOffice `dict-cs` |
| Italian | `it_IT`, `it_CH`, `it-IT`, `it` | LibreOffice `dict-it` |
| Croatian | `hr_HR`, `hr-HR`, `hr` | LibreOffice `dict-hr` |
| Turkish | `tr_TR`, `tr-TR`, `tr` | LibreOffice `dict-tr` |
| Indonesian | `id_ID`, `id-ID`, `id`, `in_ID` | LibreOffice `dict-id` |
| Spanish (Spain) | `es_ES`, `es-ES`, `es_ANY`, `es` | LibreOffice `dict-es` (RLA-ES) |
| Spanish (Mexico) | `es_MX`, `es-MX`, `es_419`, `es-419`, `es_ANY`, `es` | LibreOffice `dict-es` (RLA-ES) |
| Spanish (Latin America, and the other Spanish regions of the Americas) | `es_419`, `es-419`, `es_ANY`, `es`, `es_US`, `es_MX`, `es_AR`, `es-AR` | LibreOffice `dict-es` (RLA-ES) |
| Spanish (Uruguay) | `es_UY`, `es-UY`, `es_AR`, `es-AR`, `es_419`, `es-419`, `es_ANY`, `es` | LibreOffice `dict-es` (RLA-ES) |

Every Portuguese region uses the same `pt_BR` dictionary, so text marked *Português (Portugal)*
is checked with it too; the Language dialog and the status bar's tooltip say so.

Spanish has a dictionary per variety: text marked *Español (España)* uses `es_ES`, *Español
(México)* `es_MX`, *Español (Uruguay)* `es_UY`, and *Español (Latinoamérica)* and the other
Spanish regions of the Americas (Argentina, Colombia, the United States…) the first Latin
American one found. LibreOffice's `dict-es` has them all; without it, every variety is checked with
the Spanish that comes with Local Writer. Uruguayan Spanish also accepts the
`vos` forms of the dictionary's verbs (`tenés`, `vení`, `decime`, `decímelo`).

The files may be UTF-8 or the encoding named on the `.aff`'s `SET` line (ISO 8859-1, ISO 8859-2,
ISO 8859-9, KOI8-R and Windows-1251 are read as well; the original VERO `pt_BR` is ISO 8859-1, older
Turkish `tr_TR` dictionaries ISO 8859-9).

## Where Local Writer looks

A folder you chose (1 and 2) wins, whichever of the names it has. In the system's places (3) the
first name of the table found in any of them wins, so an installed `es_MX` is preferred to the
generic `es` that comes with Local Writer:

1. The folder set in **File › Settings › Proofing › Dictionaries folder**. This is the easiest
   way on every system, and it works for an app started from the Start menu, Finder or the Dock.
   The same pane lists the dictionary file each language found.
2. The folder in the `LOCALWRITER_DICTIONARIES` environment variable.
3. The system's usual places:

| System | Folders |
|---|---|
| Windows | `%LOCALAPPDATA%\LocalWriter\dictionaries`, `%LOCALAPPDATA%\hunspell`, `%APPDATA%\LocalWriter\dictionaries`, `%APPDATA%\hunspell`, LibreOffice's `share\extensions\dict-*` under `Program Files` (on any drive) |
| macOS | `~/Library/Spelling`, `/Library/Spelling`, `/opt/homebrew/share/hunspell`, `/usr/local/share/hunspell`, `/Applications/LibreOffice.app/Contents/Resources/extensions/dict-*` |
| Linux and BSD | `~/.local/share/hunspell`, `/usr/share/hunspell`, `/usr/share/myspell`, `/usr/share/myspell/dicts`, `/usr/local/share/hunspell`, `/usr/local/share/myspell`, LibreOffice's `share/extensions/dict-*` under `/usr/lib/libreoffice` or `/opt/libreoffice` |

## Example: Italian (`it_IT`)

The dictionaries LibreOffice ships are in the
[LibreOffice dictionaries repository](https://github.com/LibreOffice/dictionaries), each with its
own license. Any of these ways works.

### If LibreOffice is installed

Nothing to do: Local Writer finds LibreOffice's `dict-it` extension on its own. Restart Local Writer
after installing LibreOffice.

### Windows

In PowerShell:

```powershell
$d = "$env:LOCALAPPDATA\LocalWriter\dictionaries"
New-Item -ItemType Directory -Force $d | Out-Null
$base = "https://raw.githubusercontent.com/LibreOffice/dictionaries/master/it_IT"
Invoke-WebRequest "$base/it_IT.aff" -OutFile "$d\it_IT.aff" -UseBasicParsing
Invoke-WebRequest "$base/it_IT.dic" -OutFile "$d\it_IT.dic" -UseBasicParsing
```

### macOS

```sh
mkdir -p ~/Library/Spelling
cd ~/Library/Spelling
curl -fLO https://raw.githubusercontent.com/LibreOffice/dictionaries/master/it_IT/it_IT.aff
curl -fLO https://raw.githubusercontent.com/LibreOffice/dictionaries/master/it_IT/it_IT.dic
```

### Linux

From the distribution's packages:

```sh
sudo apt install hunspell-it   # Debian, Ubuntu
```

Or, without root, into your own folder:

```sh
mkdir -p ~/.local/share/hunspell
cd ~/.local/share/hunspell
curl -fLO https://raw.githubusercontent.com/LibreOffice/dictionaries/master/it_IT/it_IT.aff
curl -fLO https://raw.githubusercontent.com/LibreOffice/dictionaries/master/it_IT/it_IT.dic
```

Other languages work the same way: replace `it_IT` with the language's folder and file names from
the repository (for example `pl_PL/pl_PL.aff`; the Spanish ones are all in `es/`, for example
`es/es_MX.aff`).

## Checking that it works

- Restart Local Writer. The status bar no longer says **(no dictionary)**, and a misspelled word is
  underlined, with its correction among the suggestions.
- **File › Settings › Proofing** lists the file each language found.
- From the command line:

  ```sh
  localwriter-cli run --cmd 'text.insert={"text":"Vou impramir o documento."}' --cmd select.all --cmd 'review.language={"lang":"pt-BR"}' --cmd review.issues --print
  ```

  The `review.issues` line lists `impramir` as a spelling issue with its suggestions.
- The log file (`%APPDATA%\LocalWriter\logs\localwriter.log` on Windows) says
  `Italian spelling: no Hunspell it_IT dictionary installed` when none was found.

## The language text is checked in

**Review › Language** and the language on the status bar say what a choice applies to before it is
made, and the status bar confirms it afterwards:

- With text selected, the selected text.
- With only a caret, the whole document: its text, headers, notes, comments and text boxes, and what
  is typed next. Text marked in another language (a French quote in a Portuguese letter) keeps it.
- With the caret in such a quote, the text in that language. The menu then also offers that language
  for the whole document, which puts together a document older versions marked a word at a time.

A choice that changes nothing says so. In a narrow window the confirmation takes the place of the
word count and the language for a few seconds.

*Set Proofing Language…* has every language, and the choice between the selection and the whole
document. The list is one stop of Tab: the arrows, Home and End choose in it.
**Set As Default for New Documents** there changes this document and every new one;
**Follow the Interface Language**, there and in Settings › Language, forgets that choice. *Do not
check spelling or grammar* reaches as far as a language does, and is turned off in the same place;
with the caret in such text the status bar shows the language with **(not checked)**.

The language and *do not check* are saved in `.docx` and `.odt`. OpenDocument has one property for
both, so in an `.odt` a piece of text that isn't checked loses its language: when it is checked again
it is in the document's. The document's own language is kept, in the file's metadata.

Dictionary files other than the two bundled ones stay out of this repository: they are large, and
several are GPL or LGPL.
