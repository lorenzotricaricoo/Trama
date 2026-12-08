# Settings screen (frontend). Error messages are `settings-error-` followed by the code the
# core returns, with `_` written as `-`; provider errors are in providers.ftl.

settings-sections = Settings sections
settings-loading = Loading settings…
settings-notices-failed = Couldn’t read the startup notices.
settings-section-general = General
settings-section-providers = Providers and models
settings-section-transcription = Transcription
settings-section-recording = Recording
settings-section-data = Data and privacy
settings-section-appearance = Appearance
settings-section-claude = Claude (MCP)
settings-section-profile = Profile
settings-cancel = Cancel
settings-save = Save
settings-edit = Edit

## General

settings-interface-language = Interface language
settings-interface-language-desc = The language of menus, buttons and messages.
settings-language-system = { $platform ->
    [windows] Same as Windows
   *[other] Same as macOS
}
settings-group-startup = Startup
settings-open-at-login = Open at login
settings-open-at-login-desc = { $platform ->
    [windows] Trama starts in the notification area, without opening the window, so the shortcut and the notification area icon are ready.
   *[other] Trama starts in the menu bar, without opening the window, so the shortcut and the menu bar item are ready.
}
settings-group-notifications = Notifications
settings-notify-doubts = Tell me about new doubts
settings-notify-doubts-desc = A notification when the curator asks something it isn't sure of, while Trama is in the background.
settings-meeting-language = Meeting language
settings-meeting-language-desc = The language your meetings are held in. Transcripts and summaries use it; it is never guessed.
settings-theme = Theme
settings-theme-system = System
settings-theme-light = Light
settings-theme-dark = Dark
settings-accent = Accent colour
settings-accent-desc = The colour of buttons, selections and indicators. Red stays reserved for recording.
settings-accent-preview = Preview
settings-reduce-transparency = Reduce transparency
settings-reduce-transparency-desc = Makes the window opaque, so the desktop no longer shows through.
settings-reduce-transparency-system = { $platform ->
    [windows] On because Transparency effects is off in Windows (Settings › Accessibility › Visual effects).
   *[other] On because Reduce transparency is on in macOS (System Settings › Accessibility › Display).
}
settings-accent-lime = Lime
settings-accent-blue = Blue
settings-accent-purple = Purple
settings-accent-pink = Pink
settings-accent-red = Red
settings-accent-orange = Orange
settings-accent-yellow = Yellow
settings-accent-green = Green
settings-accent-graphite = Graphite
settings-group-accessibility = Accessibility
settings-reduce-motion = Reduce motion
settings-reduce-motion-desc = Turns off the interface's animations and transitions.
settings-reduce-motion-system = { $platform ->
    [windows] On because Animation effects is off in Windows (Settings › Accessibility › Visual effects).
   *[other] On because Reduce motion is on in macOS (System Settings › Accessibility › Display).
}

## Providers and models

settings-group-providers = Providers
settings-providers-desc = { $platform ->
    [windows] Any OpenAI-compatible service, company gateway or local server. API keys are kept in the Windows Credential Manager and never shown again.
   *[other] Any OpenAI-compatible service, company gateway or local server. API keys are kept in the macOS Keychain and never shown again.
}
settings-providers-empty = No provider yet. Add one to generate summaries.
settings-providers-failed = Couldn’t read the providers and the models chosen for each task.
settings-profile-failed = Couldn’t read your profile.
settings-profile-reload-failed = Couldn’t read your profile again: what you type here is kept.
settings-budget-failed = Couldn’t read what was spent this month.
settings-held-failed = Couldn’t read the audio still kept.
settings-provider-add = Add provider
settings-provider-add-confirm = Add
settings-provider-test = Test connection
settings-provider-testing = Testing…
# $count: models in the catalogue.
settings-provider-test-ok = Connected: { $count ->
    [one] one model available.
   *[other] { $count } models available.
}
settings-provider-edit = Edit { $name }
settings-provider-remove = Remove { $name }
settings-provider-remove-title = Remove { $name }?
settings-provider-remove-body = { $platform ->
    [windows] Its API key is deleted from the Credential Manager, and tasks that use one of its models are left without a model. What models cost so far stays in this month's spend.
   *[other] Its API key is deleted from the Keychain, and tasks that use one of its models are left without a model. What models cost so far stays in this month's spend.
}
settings-provider-remove-confirm = Remove provider
settings-provider-dialog-add = Add a provider
settings-provider-dialog-edit = Edit { $name }
settings-provider-name = Name
settings-provider-url = Address
settings-provider-url-desc = { $platform ->
    [windows] The base URL of the API, for example https://api.example.com/v1. Plain http:// works only for servers on this computer or the local network.
   *[other] The base URL of the API, for example https://api.example.com/v1. Plain http:// works only for servers on this Mac or the local network.
}
settings-provider-needs-key = This provider needs an API key
settings-provider-key = API key
settings-provider-key-desc = { $platform ->
    [windows] Saved in the Windows Credential Manager.
   *[other] Saved in the macOS Keychain.
}
settings-provider-key-replace = { $platform ->
    [windows] A key is saved in the Credential Manager. Type a new one only to replace it. A new address on another server needs a new key.
   *[other] A key is saved in the Keychain. Type a new one only to replace it. A new address on another server needs a new key.
}
settings-key-none = No key needed
settings-key-stored = { $platform ->
    [windows] Key in the Credential Manager
   *[other] Key in the Keychain
}
settings-key-missing = Key missing
settings-provider-connected = Connected · { $count ->
    [one] { $count } model
   *[other] { $count } models
}
settings-provider-untested = Not tried yet
# $count: models; $date: last catalogue read.
settings-catalog-fetched = { $count ->
    [one] One model
   *[other] { $count } models
}, read { $date }
settings-models = { $count ->
    [0] Models
    [one] One model
   *[other] { $count } models
}
settings-models-list = Models
settings-models-empty = No models yet. Test the connection to read the catalogue, or add a model by hand.
settings-model-add = Add model by hand
settings-model-edit = Edit { $model }
settings-model-limits = Context { $context } · reply { $output } tokens
settings-model-context-unknown = Context size unknown
settings-model-unlisted = Not in the catalogue
settings-model-prices = { $input } in · { $output } out per million tokens
settings-model-no-price = No price
settings-model-dialog-add = Add a model
settings-model-dialog-edit = { $model }
settings-model-id = Model id
settings-model-context = Context window (tokens)
settings-model-output = Longest reply (tokens)
settings-model-from-catalog = { $value } in the catalogue
settings-model-input-price = Price per million prompt tokens
settings-model-output-price = Price per million reply tokens
settings-model-reasoning = Reasoning
settings-model-reasoning-desc = How much the model thinks before it answers, in the word its provider uses: for example low, medium or high, and off, none or minimal to turn it down. It is sent with every request. Empty: the model decides. Less reasoning is faster and costs less; “Check this model” tells whether the result holds.
# In the row of a model that has one. $level is the provider's word, for example "low".
settings-model-reasoning-set = Reasoning { $level }
settings-model-dialog-hint = Leave a field empty to use the catalogue's value, or to leave the price unknown. Prices are only used to track costs.

settings-group-tasks = Model per task
settings-tasks-desc = Each task uses the model you choose for it.
settings-task-summary = Summaries
settings-task-summary-desc = Title, summary and key points of each meeting. A small, cheap model is enough.
settings-task-no-model = No model
settings-task-extraction = Curator
settings-task-extraction-desc = Assigns each source to projects and finds people, decisions, actions, requirements and open questions. A small, cheap model is enough.
# A task's description with the model recommended for it; $description: the task's description, $model: the model's id.
settings-task-recommended = { $description } { $model } is recommended.
settings-task-model-option = { $provider } › { $model }
settings-task-uncalibrated = { $model } is not calibrated for the curator yet: it applies on its own only the changes it is surest of, and sends more of them to your review.
settings-task-page_writing = Pages
settings-task-page_writing-desc = Writes the project and person pages from what the curator found. A stronger model writes better pages.
settings-task-answers = Answers
settings-task-answers-desc = Answers your questions in Ask, from your meetings, notes and documents. Your question and the passages found are sent to this model.
settings-task-embeddings = Embeddings
settings-task-embeddings-desc = Lets Ask find what your meetings, notes and documents say in other words. The text of your whole library is sent to this model to be indexed, and each question too. A model on this computer sends nothing out.
# The check of the embeddings model, run when it is chosen: one short invented text.
# $model: the model's id; $dimensions: the length of its vectors.
settings-embeddings-checking = Checking that { $model } makes embeddings…
settings-embeddings-works = { $model } makes embeddings: vectors of { $dimensions } numbers.
# How far the library is indexed for the embeddings model. , : pieces of text.
settings-embeddings-index-waiting = Your library will be indexed in the background, when nothing else is running.
settings-embeddings-indexing = Indexing your library in the background: { $done } of { $total } pieces.
settings-embeddings-indexed = Your library is indexed: { $total } pieces. Ask also finds what is said in other words.
settings-embeddings-index-stopped = Indexing stopped. It starts again by itself in a few minutes; until then Ask searches by words.

# "Check this model" (#375): the bundled invented texts through the real steps of a task.
settings-model-check = Check this model
settings-model-check-again = Check again
# The group of the check, for assistive technologies; $model: the model's id.
settings-model-check-label = Check of { $model }
settings-model-check-estimating = Working out what the check costs…
# $model: the model's id; $texts: how many invented texts; $requests: about how many calls; $tokens: about how many tokens; $cost: about what it costs.
settings-model-check-confirm = The check calls { $model } { $requests ->
    [one] once
   *[other] about { $requests } times
} with { $texts ->
    [one] a short invented text
   *[other] { $texts } short invented texts
} through the real steps of this task: about { $tokens } tokens, about { $cost }. It counts against the monthly budget.
settings-model-check-confirm-unpriced = The check calls { $model } { $requests ->
    [one] once
   *[other] about { $requests } times
} with { $texts ->
    [one] a short invented text
   *[other] { $texts } short invented texts
} through the real steps of this task: about { $tokens } tokens. The model has no price, so its cost is not known.
settings-model-check-start = Start the check
settings-model-check-not-now = Not now
settings-model-check-cancel = Cancel the check
settings-model-check-starting = Starting the check…
# $step: the step's name (below); $source and $sources: which invented text, of how many.
settings-model-check-running = { $sources ->
    [one] Checking: { $step }…
   *[other] Checking: { $step }, text { $source } of { $sources }…
}
settings-model-check-step-assignment = projects
settings-model-check-step-extraction = extraction
settings-model-check-step-filter = filter
settings-model-check-step-linking = links to earlier items
settings-model-check-step-summary = summary
settings-model-check-step-page = page
settings-model-check-cancelled = Check cancelled. The calls already made count against the budget.
settings-model-check-verdict-good = Good for this task
settings-model-check-verdict-warning = Usable, with a warning
settings-model-check-verdict-not_usable = Not usable for this task
# The reasons of the verdict. $step: a step's name; $found and $of: counts; $format: a request format; $threshold: a percentage.
settings-model-check-reason-no_structure = The { $step } step never got its answer in the structure asked for.
settings-model-check-reason-quotes_not_found = Only { $found } of { $of } quotes were found word for word in the text: what it finds could not be shown where it was said.
settings-model-check-reason-citations_not_given = Only { $found } of { $of } citations point to the facts the page was given.
settings-model-check-reason-nothing_found = It found none of the { $of } facts the texts hold.
settings-model-check-reason-fallback_format = It answers in the structure asked for only when the structure is spelled out in the request ({ $format }), which may be less reliable.
settings-model-check-reason-retried = The { $step } step had to be asked more than once.
settings-model-check-reason-some_quotes_not_found = { $found } of { $of } quotes were found word for word in the text; the others would be dropped.
settings-model-check-reason-some_citations_not_given = { $found } of { $of } citations point to the facts the page was given; the others would be dropped.
settings-model-check-reason-facts_missed = It found { $found } of the { $of } facts the texts hold.
settings-model-check-reason-nothing_confident = No item reached the { $threshold }% confidence the curator acts on: every change would wait for your review.
# The detail of a check, joined with " · ".
settings-model-check-format = Format: { $format }
settings-model-check-quotes = Quotes found: { $found } of { $of }
settings-model-check-citations = Citations to given facts: { $found } of { $of }
settings-model-check-facts = Facts found: { $found } of { $of }
settings-model-check-confidence = Confidence { $min }–{ $max }%, median { $median }%: { $confident } of { $items } at { $threshold }% or more
settings-model-check-usage = { $seconds } s, { $requests ->
    [one] 1 call
   *[other] { $requests } calls
}, { $tokens } tokens

# Profile: the user, the person with `is_me`.
settings-group-profile = Who you are
settings-profile-desc = Your name and the other names people use for you. You are listed on the People page like everyone else.
settings-profile-curator = Your voice is the microphone track: when you say “I'll do it” in a meeting, the curator gives the action to you, and it recognises you by these names.
settings-profile-save = Save
settings-profile-revert = Discard changes
settings-profile-saved = Saved
profile-name = Name
profile-name-placeholder = First and last name
profile-role = Role
profile-role-placeholder = For example, product manager
profile-aliases = Other names
profile-aliases-empty = None yet
profile-aliases-desc = A short name, a nickname, or how colleagues spell your name. Press Return to add it.
profile-alias-new = New other name
profile-alias-placeholder = Nickname or short name
profile-alias-add = Add
# React Aria reads the name of the tag after it.
profile-alias-remove = Remove

settings-group-budget = Usage and budget
settings-budget-desc = What language models cost this month, from the prices you set. The month starts on the 1st (UTC).
settings-budget-month = This month
settings-budget-spent-of = { $spent } of { $budget }
settings-budget-usage = { $requests ->
    [one] One request
   *[other] { $requests } requests
}, { $input } prompt and { $output } reply tokens
settings-budget-unpriced = { $count ->
    [one] One request used a model without a price, so the real spend is higher.
   *[other] { $count } requests used models without a price, so the real spend is higher.
}
settings-budget-warning = You have used more than { $percent }% of this month's budget.
settings-budget-exceeded = This month's budget is used up. Tasks still run because the limit is off.
settings-budget-exceeded-blocked = This month's budget is used up: tasks that need a model fail with an error until you raise it or turn the limit off.
settings-currency = Currency
settings-currency-desc = For prices and the budget. Amounts are not converted.
settings-budget-amount = Monthly budget
settings-budget-amount-desc = Leave empty for no budget.
settings-budget-warn = Warn from
settings-budget-enforce = Stop at the budget
settings-budget-enforce-desc = Refuse calls to a model once the budget is used up, also in the middle of a task, which then fails with an error. It only works with models that have a price: the others are refused.
# $count: models chosen for a task without a price; $models: their ids.
settings-budget-price-missing = { $count ->
    [one] { $models } has no price, so with the limit on its tasks are refused. Set its prices under Providers.
   *[other] { $models } have no price, so with the limit on their tasks are refused. Set their prices under Providers.
}

## Transcription

settings-group-transcription = Transcription model
settings-model-desc = { $platform ->
    [windows] Meetings are transcribed on this computer: the audio never leaves it. The model is downloaded once.
   *[other] Meetings are transcribed on this Mac: the audio never leaves it. The model is downloaded once.
}
settings-model-name = Parakeet Ultra
settings-model-spec = fp32 · { $size }
settings-model-fact-languages = 25 languages
settings-model-fact-languages-desc = European, English included
settings-model-fact-local = { $platform ->
    [windows] On the computer
   *[other] On the Mac
}
settings-model-fact-local-desc = Audio never leaves the computer
settings-model-fact-offline = Offline
settings-model-fact-offline-desc = Transcribes without a connection too
settings-model-state-missing = Not downloaded
settings-model-state-downloading = Downloading
settings-model-state-verifying = Checking
settings-model-state-ready = Ready
settings-model-state-corrupt = Damaged
settings-model-downloading = Downloading
settings-model-verifying = Checking the files
settings-model-progress = { $done } of { $total }
settings-model-download = Download
settings-model-resume = Resume download
settings-model-download-again = Download again
settings-model-pause = Pause
settings-model-cancel-check = Stop the check
settings-model-verify = Check the files
settings-model-remove = Remove
settings-model-remove-title = Remove the transcription model?
settings-model-remove-body = New meetings can't be transcribed until you download it again (about 2.5 GB). Transcripts you already have are kept.
settings-model-remove-confirm = Remove model
settings-model-credit = Parakeet Ultra by Moondream, based on NVIDIA Parakeet TDT 0.6B v3, licensed under CC BY 4.0.

## Recording

settings-microphone = Microphone
settings-microphone-desc = Following the system default also follows its changes during a meeting.
settings-microphone-default = System default
settings-microphone-missing = Chosen microphone (not connected)
settings-microphone-refresh = Refresh devices
settings-group-shortcut = Global shortcut
settings-shortcut = Start and stop recording
settings-shortcut-desc = Works from any app, without opening Trama.
settings-shortcut-change = Change shortcut
settings-shortcut-stop = Cancel
settings-shortcut-press = Press the keys…
settings-shortcut-recording = Press the new shortcut, with at least { $keySuper }, { $keyAlt } or { $keyControl }. Press Escape to cancel.
settings-shortcut-reset = Restore default
settings-key-space = Space

## Data and privacy

settings-group-retention = Audio retention
settings-retention-desc = The transcript is what Trama keeps; the audio is optional.
settings-retention = Keep meeting audio
settings-retention-never = Never
settings-retention-never-desc = Deleted as soon as the transcription succeeds.
settings-retention-7_days = 7 days
settings-retention-7_days-desc = Lets you listen again or check the transcript for a week.
settings-retention-30_days = 30 days
settings-retention-30_days-desc = Kept for a month after the transcription.
settings-retention-always = Always
settings-retention-always-desc = Kept until you delete the meeting. Uses the most space.
settings-retention-note = Without audio a meeting can't be transcribed again with a better engine. Trama always asks before deleting audio you already have.
settings-retention-held = { $count ->
    [one] One recording from before this update still has its audio: Trama keeps it until you confirm that the setting applies to it too.
   *[other] { $count } recordings from before this update still have their audio: Trama keeps it until you confirm that the setting applies to them too.
}
settings-retention-held-apply = Apply the setting to them
settings-retention-confirm-title = Delete audio you already have?
settings-retention-confirm-now = { $count ->
    [one] The audio of 1 recording will be deleted now.
   *[other] The audio of { $count } recordings will be deleted now.
}
settings-retention-confirm-later = { $count ->
    [one] The audio of 1 recording will be deleted { $days } days after its transcription.
   *[other] The audio of { $count } recordings will be deleted { $days } days after their transcription.
}
settings-retention-confirm-undo = Transcripts and notes stay. Deleted audio can't be recovered: this can't be undone.
settings-retention-confirm = Delete audio
settings-group-leaves = { $platform ->
    [windows] What leaves the computer
   *[other] What leaves the Mac
}
settings-leaves-desc = Trama sends out only the text a task needs, and only to the provider you chose.
settings-leaves-audio = Audio
settings-leaves-audio-desc = { $platform ->
    [windows] Never. It stays on the computer and is transcribed here.
   *[other] Never. It stays on the Mac and is transcribed here.
}
settings-leaves-sources = Source text
settings-leaves-sources-desc = Only the passages an answer needs, to the chosen provider.
settings-leaves-index = Data and indexes
settings-leaves-index-desc = { $platform ->
    [windows] Always on the computer.
   *[other] Always on the Mac.
}
settings-group-library = Library
settings-library-desc = { $platform ->
    [windows] Your meetings, notes and their audio, in one folder on this computer.
   *[other] Your meetings, notes and their audio, in one folder on this Mac.
}
settings-group-logs = Diagnostic logs
settings-logs-desc = { $platform ->
    [windows] What Trama did and what went wrong, as ids, counts and codes: never what your meetings, notes and documents say. One file a day, kept for seven days on this computer.
   *[other] What Trama did and what went wrong, as ids, counts and codes: never what your meetings, notes and documents say. One file a day, kept for seven days on this Mac.
}
settings-library-reveal = { $platform ->
    [windows] Show in File Explorer
   *[other] Show in Finder
}
settings-library-change = Change…
settings-library-default = Use the default location
settings-library-restart = At the next start Trama opens the library in { $path }. The current library is not moved.
settings-library-overridden = The location is set by TRAMA_LIBRARY for development.
settings-library-confirm-title = Use this folder for the library?
settings-library-confirm-body = Trama opens the library here at the next start. Nothing is moved or deleted: to bring your current library, quit Trama and move its folder here yourself.
settings-library-confirm = Use this folder
settings-warning-library-maybe-synced = This folder may be synced by iCloud Drive, which can damage an open library. A folder outside Documents and Desktop is safer.
settings-warning-library-exists = This folder already holds a Trama library: it will be opened as it is.

## Backups (Settings › Data and privacy)

settings-group-backups = Backups
settings-backups-desc = Copies of the library, kept in a Backups folder in Trama's own folder on this computer, apart from the library. A copy holds your meetings, notes, transcripts, summaries and what the curator knows. It doesn't hold the audio, the files kept of your documents, the provider keys or the settings.
settings-backups-last = Last copy { $date }
settings-backups-count = { $count ->
    [one] 1 copy kept
   *[other] { $count } copies kept
}
settings-backups-none = No copy yet
settings-backups-empty = Trama makes the first one a few minutes after it opens, unless a meeting is being recorded. You can also make one now.
settings-backups-now = Back up now
settings-backups-list = Copies of the library
settings-backups-item = { $reason } · { $size }
settings-backups-reason-daily = Daily
settings-backups-reason-before-migration = Before an update
settings-backups-reason-manual = Made by you
settings-backups-reason-before-restore = Before a restore
settings-backups-rule = Trama makes a copy every day while it's open, never during a recording, one before an update changes the library, and one before a copy is restored. It keeps the last 7 daily copies, the last 3 made before an update and the last 3 made before a restore.
# $date: when the copy was made.
settings-backups-restore = Restore…
settings-backups-restore-label = Restore the copy of { $date }…
settings-restore-confirm-title = Restore the copy of { $date }?
settings-restore-confirm-body = The library goes back to how it was on { $date }. Meetings, notes and changes you made since then won't be in it any more.
settings-restore-confirm-kept = Before restoring, Trama keeps the library as it is now as a backup, so you can go back to it. The audio files and the files of your documents are not touched.
settings-restore-confirm = Restore
# A damaged library, in the notice at start ($backup: the newest backup's file name).
settings-restore-damaged = Restore the newest backup…
settings-restore-damaged-title = Restore the newest backup?
settings-restore-damaged-body = The library goes back to how it was in { $backup }. What was added or changed after that copy was made won't be in it.
settings-restore-damaged-kept = The damaged files are kept as they are, in a folder next to the backups. The audio files and the files of your documents are not touched.
# Shown once the window is back on Home ($folder: where the damaged files went).
settings-restored-notice = The library is back as it was on { $date }. The library as it was before is kept in your backups.
settings-restored-damaged-notice = The library is back as it was on { $date }. The damaged files are kept in { $folder }.
settings-backups-failed = Couldn’t read the backups.

## Exporting the library (Settings › Data and privacy › Export, #388)

settings-group-export = Export
settings-export-desc = A copy of what Trama knows as files you can read without it, in a folder you choose: a Markdown file for each meeting, note, document, project and person, a copy of each document’s file, the knowledge as JSON, and a list of every file with its checksum.
settings-export-leaves-out = It leaves out the audio, the provider keys and the settings, and nothing in the trash goes in.
settings-export-now = Export the library…
settings-export-cancel = Cancel
settings-export-dialog-title = Choose where to export the library
settings-export-progress-label = Export of the library
settings-export-progress = Exporting… { $done } of { $total }
settings-export-done = Exported to “{ $name }”: { $meetings ->
    [one] 1 meeting
   *[other] { $meetings } meetings
}, { $notes ->
    [one] 1 note
   *[other] { $notes } notes
}{ $documents ->
    [0] {""}
    [one] , 1 document
   *[other] , { $documents } documents
}, { $projects ->
    [one] 1 project
   *[other] { $projects } projects
}, { $people ->
    [one] 1 person
   *[other] { $people } people
}.
settings-export-reveal = Show in folder
settings-export-cancelled = Export cancelled. Nothing was written.

## Starting over (Settings › Data and privacy › Library)

settings-start-over-reread = Read everything again
settings-start-over-reread-desc = Keeps your meetings, notes and documents and clears what the curator made from them: projects, people, doubts, the history. Then it reads every source again.
settings-start-over-clear = Clear what the curator knows…
settings-start-over-fresh = Start over
settings-start-over-fresh-desc = { $platform ->
    [windows] Moves the library to the Recycle Bin and starts an empty one. The settings, the provider keys and the transcription model stay.
   *[other] Moves the library to the Trash and starts an empty one. The settings, the provider keys and the transcription model stay.
}
settings-start-over-delete = Delete the library…
settings-start-over-library-recording = Not while a meeting is being recorded: stop the recording first.
settings-start-over-library-transcribing = Not while a meeting is being transcribed: wait for it to finish, or cancel it.
settings-start-over-goes = Goes
settings-start-over-stays = Stays
settings-clear-confirm-title = Clear what the curator knows?
settings-clear-confirm-goes = { $projects ->
    [one] 1 project
   *[other] { $projects } projects
}, { $people ->
    [one] 1 person
   *[other] { $people } people
} and { $doubts ->
    [one] 1 doubt
   *[other] { $doubts } doubts
}, with every decision, action, requirement and open question, the history, the notes to the curator and the pages.
settings-clear-confirm-stays = { $sources ->
    [one] 1 source
   *[other] { $sources } sources
} with their audio and summaries{ $trash ->
    [0] {""}
    [one] {" "}(and 1 in the trash)
   *[other] {" "}(and { $trash } in the trash)
}; your profile; the settings.
settings-clear-confirm-reread = { $sources ->
    [0] There are no sources to read again.
    [one] The curator then reads the source again. That takes several calls to the provider, all counted in the month's spend.
   *[other] The curator then reads the { $sources } sources again, one at a time, oldest first; those in the trash are not read. Each source takes several calls to the provider, all counted in the month's spend; if the budget is reached, it waits for the next month. The top of the window shows how far it got.
}
settings-clear-confirm = Clear and read again
settings-delete-confirm-title = Delete the library?
settings-delete-confirm-body = { $platform ->
    [windows] The library folder goes to the Recycle Bin and an empty library takes its place. Until the Recycle Bin is emptied, it can be restored from there.
   *[other] The library folder goes to the Trash and an empty library takes its place. Until the Trash is emptied, it can be put back from the Finder.
}
settings-delete-confirm-goes = { $sources ->
    [one] 1 source
   *[other] { $sources } sources
} with their audio{ $trash ->
    [0] {""}
    [one] {" "}(and 1 in the trash)
   *[other] {" "}(and { $trash } in the trash)
}, { $projects ->
    [one] 1 project
   *[other] { $projects } projects
}, { $people ->
    [one] 1 person
   *[other] { $people } people
}, { $doubts ->
    [one] 1 doubt
   *[other] { $doubts } doubts
}: everything in the library.
settings-delete-confirm-stays = Your profile, the settings, the providers and their keys, the month's spend and the transcription model.
settings-delete-confirm = { $platform ->
    [windows] Move to Recycle Bin
   *[other] Move to Trash
}
# Shown once the window is back on Home.
settings-cleared-notice = { $sources ->
    [0] What the curator knew is cleared.
    [one] What the curator knew is cleared: it is reading your source again.
   *[other] What the curator knew is cleared: it is reading your { $sources } sources again.
}
settings-deleted-notice = { $platform ->
    [windows] The old library is in the Recycle Bin. This one is new.
   *[other] The old library is in the Trash. This one is new.
}

## Claude (MCP)

settings-group-agents = Agents
settings-agents-desc = An MCP client such as Claude Code or Claude Desktop can search your sources and read a project's brief while Trama is open. It only reads: it never changes the library.
settings-agents-read = Let agents read this library
settings-agents-read-desc = { $platform ->
    [windows] Off until you turn it on. Trama answers only agents on this computer, through a private connection that never goes on the network, and only while it is open.
   *[other] Off until you turn it on. Trama answers only agents on this Mac, through a private connection that never goes on the network, and only while it is open.
}
settings-group-agents-add = Add Trama to a client
settings-agents-add-desc = { $platform ->
    [windows] Run this line in a terminal to add Trama to Claude Code. Other MCP clients take the same path as the command to start.
   *[other] Run this line in Terminal to add Trama to Claude Code. Other MCP clients take the same path as the command to start.
}
settings-agents-line = Line that adds Trama to Claude Code
settings-agents-copy = Copy
settings-agents-copied = { $platform ->
    [windows] Copied. Paste it in a terminal.
   *[other] Copied. Paste it in Terminal.
}
settings-agents-copy-failed = Couldn't copy the line. Select it and copy it by hand.
settings-agents-library-named = The line names this library, because the server wouldn't find it by itself.
settings-agents-no-server = This build of Trama has no trama-mcp next to it. Build it with cargo build -p trama-mcp, or use the app made by npm run bundle.

## Errors, by code

settings-error-internal = Something went wrong. Try again.
settings-error-storage = Trama couldn't read or save the settings in the library.
settings-error-invalid-setting = This value can't be saved.
settings-error-model-check-running = A check of this task is already running.
settings-error-audio-deletion-unconfirmed = Confirm first that the audio you already have can be deleted.
settings-error-config-write = { $platform ->
    [windows] Trama couldn't save the settings on this computer.
   *[other] Trama couldn't save the settings on this Mac.
}
settings-error-name-required = Give the provider a name.
settings-error-url-scheme = The address must start with https:// (or http:// for a local server).
settings-error-url-invalid = This isn't a valid address.
settings-error-url-insecure = { $platform ->
    [windows] Plain http:// works only for servers on this computer or the local network. Use https://.
   *[other] Plain http:// works only for servers on this Mac or the local network. Use https://.
}
settings-error-unsupported-language = This language isn't available.
settings-error-unknown-appearance = This appearance isn't available.
settings-error-invalid-shortcut = Use a key with at least { $keySuper }, { $keyAlt } or { $keyControl }, for example { $keyExample }.
settings-error-shortcut-reserved = { $platform ->
    [windows] Windows or Trama already uses this shortcut. Choose another, for example with { $keyAlt } or { $keyControl }.
   *[other] macOS or Trama already uses this shortcut. Choose another, for example with { $keyAlt } or { $keyControl }.
}
settings-error-shortcut-taken = Trama can't listen for this shortcut: another app may be using it. Choose another.
settings-error-login-item-failed = { $platform ->
    [windows] Couldn't change opening at login. Try again, or check Settings › Apps › Startup.
   *[other] Couldn't change opening at login. Try again, or check System Settings › General › Login Items.
}
settings-error-local-api-failed = Trama couldn't open the connection agents use, so the setting is still off. Try again; if it keeps failing, quit Trama and open it again.
settings-error-library-not-absolute = Choose a folder on a disk.
settings-error-library-not-a-folder = This isn't a folder.
settings-error-library-folder-not-empty = This folder has other files in it. Choose an empty folder or one that already holds a Trama library.
settings-error-library-synced = This folder is synced by iCloud Drive or another cloud service, which can damage an open library. Choose a folder outside it.
settings-error-library-not-writable = Trama can't write in this folder. Choose one you have permission to change.
settings-error-library-recording = A meeting is being recorded: stop the recording, then try again.
settings-error-library-transcribing = A meeting is being transcribed: wait for it to finish or cancel it, then try again.
settings-error-library-other-files = { $platform ->
    [windows] The library folder also holds other files, which would go to the Recycle Bin with it. Move them out, then try again.
   *[other] The library folder also holds other files, which would go to the Trash with it. Move them out, then try again.
}
settings-error-trash-failed = { $platform ->
    [windows] The library couldn't be moved to the Recycle Bin. Nothing was deleted.
   *[other] The library couldn't be moved to the Trash. Nothing was deleted.
}
settings-error-trash-failed-closed = { $platform ->
    [windows] The library couldn't be moved to the Recycle Bin, and nothing was deleted, but it couldn't be opened again. Quit Trama and open it again.
   *[other] The library couldn't be moved to the Trash, and nothing was deleted, but it couldn't be opened again. Quit Trama and open it again.
}
settings-error-library-is-link = { $platform ->
    [windows] The library folder is a link to another folder: only the link would go to the Recycle Bin, and the library would stay where it is. Choose the real folder with Change…, then try again.
   *[other] The library folder is a link to another folder: only the link would go to the Trash, and the library would stay where it is. Choose the real folder with Change…, then try again.
}
settings-error-library-put-back = No new library could be created, so the old one was put back where it was. Nothing was deleted.
settings-error-library-put-back-closed = No new library could be created, so the old one was put back where it was, and nothing was deleted, but it couldn't be opened again. Quit Trama and open it again.
settings-error-library-not-recreated = { $platform ->
    [windows] The library is in the Recycle Bin, but a new one couldn't be created. Quit Trama; to keep the old library, put it back from the Recycle Bin before opening Trama again.
   *[other] The library is in the Trash, but a new one couldn't be created. Quit Trama; to keep the old library, put it back from the Trash before opening Trama again.
}
settings-error-backup-running = Trama is already backing up the library. Wait for it to finish, then try again.
settings-error-backup-damaged = The backup didn't pass its check, so it was deleted. Your earlier backups are as they were. Try again.
settings-error-backup-failed = Trama couldn't write the backup. Check that the disk has free space, then try again.
settings-error-export-running = Trama is already exporting the library. Wait for it to finish.
settings-error-export-failed = Trama couldn't write the export, and left nothing half-written. Check that the disk has free space and that you can write in that folder, then try again.
settings-error-export-inside-library = Choose a folder outside the library: an export can't go inside it.
settings-error-export-destination = Trama can't write in that folder. Choose another one.
settings-error-restore-not-found = That copy is no longer in the backups folder. Nothing changed.
settings-error-restore-damaged = That copy didn't pass its check, so it wasn't restored. Nothing changed. Try an earlier copy.
settings-error-restore-other-library = That copy is of another library, so it wasn't restored. Nothing changed.
settings-error-restore-newer = That copy was made by a newer version of Trama. Update Trama to restore it. Nothing changed.
settings-error-restore-job-running = Trama is working on the library: a transcription, a summary or the curator. Wait for it to finish, then try again.
settings-error-restore-unknown-library = Trama can't tell which library the damaged file is, so it can't know which copies are its. Nothing changed.
settings-error-restore-failed = Trama couldn't restore the copy. The library is as it was.
settings-error-restore-failed-closed = Trama couldn't open the library again. Quit Trama and open it again: nothing was lost, and the library as it was is kept next to your backups.
settings-error-model-not-enough-space = There isn't enough free space on the disk for the model.
settings-error-model-network = The download was interrupted. Check the connection and resume it.
settings-error-model-http-status = The download server refused the request. Try again later.
settings-error-model-size-mismatch = A downloaded file has the wrong size. Download it again.
settings-error-model-checksum-mismatch = A downloaded file is damaged. Download it again.
settings-error-model-cancelled = The download was stopped.
settings-error-model-io = Trama couldn't write the model files.
settings-error-model-panicked = The download stopped because of an error in Trama.
settings-error-capture-no-input-device = No microphone is connected.
settings-error-capture-device-open-failed = The microphone list can't be read right now.

## Problems found at start ($path: the folder or file; $openLibrary: the library open instead;
## $found, $supported: schema versions; $backup: the newest backup's file name, or none;
## $backupsDir: the backups folder)

settings-notice-settings-reset = The settings file couldn't be read, so the defaults are in use. The damaged file is kept next to it as settings.json.corrupt.
settings-notice-settings-unreadable = The settings file couldn't be read, so the defaults are in use. Changes aren't saved, so that the file is not overwritten: check { $path }.
settings-notice-library-unavailable = Trama couldn't open your library in { $path }: its disk isn't connected, or Trama can't read or write that folder. Meetings you record now go to the default library, in { $openLibrary }. Connect the disk or check the folder's permissions, then restart Trama.
settings-notice-library-failed = No library could be opened in { $path }, so nothing can be recorded. Check that the disk is connected and that you can write to it, then restart Trama.
settings-notice-library-newer = The library in { $path } was saved by a newer version of Trama (library version { $found }; this version reads up to { $supported }). It wasn't opened, and no other library was opened in its place. Update Trama, then open it again.
settings-notice-library-locked = The library in { $path } is open in another Trama. It wasn't opened here, and no other library was opened in its place. Close the other Trama, then restart this one.
settings-notice-library-backup-failed = The library in { $path } needs an update, and Trama first copies it to { $backupsDir }. The copy couldn't be written, so the library was left as it was and isn't open. Free some space on the disk or check that you can write to that folder, then restart Trama.
settings-notice-library-damaged = { $backup ->
    [none] The library in { $path } is damaged, so Trama didn't open it and changed nothing in it. There is no backup to restore in { $backupsDir }. Don't delete the folder: make a copy of it before you try anything else.
   *[other] The library in { $path } is damaged, so Trama didn't open it and changed nothing in it. Restore the newest backup, { $backup }, from { $backupsDir }: Trama keeps the damaged files, as they are, next to the backups.
}
