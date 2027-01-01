# Changelog

## [0.2.0](https://github.com/dobsontom/lately/compare/v0.1.0...v0.2.0) (2027-01-01)


### Features

* explain the symbols in the help ([66b17b4](https://github.com/dobsontom/lately/commit/66b17b4acd5c22722a4f0bd1fa1b0b63e9d38f1e))
* list what is new in a section of its own ([5c2186e](https://github.com/dobsontom/lately/commit/5c2186e271185926c5c0165ae66ac936fbf6f0cd))
* show what each step changed, and mark the ones to look at ([82a3072](https://github.com/dobsontom/lately/commit/82a30722e0b038f2eb660082498933cf3fbd82aa))
* update everything with u, and run the selected step with r ([61de076](https://github.com/dobsontom/lately/commit/61de0762f0d9222955c06a9ccf9fa6d5272a8353))
* use the same colours and wording throughout ([640a153](https://github.com/dobsontom/lately/commit/640a153b7805263ec49a9a70a8b65aa9b0070dc9))


### Bug Fixes

* keep a panel's title bold in every terminal ([fcdcb91](https://github.com/dobsontom/lately/commit/fcdcb915c2486d0d5ae2446118a93fd3bf2ac207))
* keep breaking changes marked once they are no longer new ([27521a3](https://github.com/dobsontom/lately/commit/27521a3faa5a47312da8eb10d5f5436697364dbe))
* show versions without their leading v ([c9ae048](https://github.com/dobsontom/lately/commit/c9ae048733802c661b528549bdd0ff7c852e16bf))

## 0.1.0 (2026-12-31)

The first release of Lately, which runs the updates for all your tools at once, then shows you what
changed beside the release notes.

* Updates anything that a command can: package managers, plugins, or your own scripts.
* Runs updates side by side, in the order you need. You can cancel one or run it again while the
  others carry on.
* Picks out the warnings from each update, and can check that things still work afterwards.
* Sees changes made outside it too, whether by you, another program, or a tool updating itself.
* Finds the release notes for every version in between, and marks likely breaking changes.
* Can ask a language model what in the notes affects your own config.
