# Security

Please report security problems in private. Do not open a public issue for them.

Use [a private report on GitHub](https://github.com/BatchRouter/SortWiz/security/advisories/new), or write to hello@batchrouter.com with "SortWiz security" as the subject.

Say what you did, what happened and which version you used. If a file causes the problem, attach one without private content in it.

## What SortWiz protects

* It shows every move before it happens, and does only what the preview showed.
* It never deletes a file or replaces one that is already there.
* A file or folder name inside a photo, song or document cannot lead out of the folder you chose, and neither can a link inside that folder.
* It writes down each run first, so that it can be undone.
* It contacts no online service until you turn it on, and then only over https.

## What it does not protect

Another program of your account that swaps a folder for a link in the moment between the check and the move is not stopped. When a file moves to another disk on Windows, it gets the access rights of its new folder.

The keys for online services are saved as plain text in your settings folder. Other programs of your account can read them. SortWiz reads files from anywhere, so keep it up to date.
