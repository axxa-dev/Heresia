# Heresia languages

This branch holds the translations of Heresia, a gettext file for each language and version. Nothing here is run: the
application fetches a file only when a person chooses that language, or their device is set to it, and shows English for
whatever a file does not say.

```
languages/<version>/languages.json   which languages there are, and how much each says
languages/<version>/<tag>.po         one of them
```

A file marked `X-Translation: ai` was translated by a machine and not gone over by a person.
