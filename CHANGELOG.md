# Changelog

## [0.3.2](https://github.com/dobsontom/lately/compare/v0.3.1...v0.3.2) (2027-01-01)


### Bug Fixes

* **ui:** join up list items split over several lines ([c441d20](https://github.com/dobsontom/lately/commit/c441d20334931af9da3fc78d1a819373f42274c3))
* **ui:** widen the list of steps ([09faecb](https://github.com/dobsontom/lately/commit/09faecbddb0e9f971ad2652e6b6298ff3a8bb41a))

## [0.3.1](https://github.com/dobsontom/lately/compare/v0.3.0...v0.3.1) (2027-01-01)


### Bug Fixes

* let another update run once the last one has finished ([7dfd260](https://github.com/dobsontom/lately/commit/7dfd2603f532af1d1e77dac7371f3eebc3464232))

## [0.3.0](https://github.com/dobsontom/lately/compare/v0.2.0...v0.3.0) (2027-01-01)


### Features

* add up and upgrade as other names for update ([5db45d2](https://github.com/dobsontom/lately/commit/5db45d2bea9e2b1297bfa90be6c089a805f1654b))
* check changes against your config with c or C instead of e, and keep the answers ([912e9c4](https://github.com/dobsontom/lately/commit/912e9c45465c883031af97d40dba0d0687a5851a))
* lay out commit lists and nested bullets in the release notes ([bc1f582](https://github.com/dobsontom/lately/commit/bc1f582ab491a63d3635f27b167b698f49de44ae))
* let u, g, G, enter, and esc work in both views ([3d9b406](https://github.com/dobsontom/lately/commit/3d9b4062b2aaf20228d1eed10aa552265b7b1a19))
* list only the latest changes, and show older ones with m ([a742937](https://github.com/dobsontom/lately/commit/a7429379422d425a13947f7d37a368b44ae2505e))
* mark backward-incompatible changes as breaking ([6ea4bcb](https://github.com/dobsontom/lately/commit/6ea4bcb09bbac629db2d5298b04411cbd162bd1d))
* open logs and release notes in your editor with e ([a6a4fc2](https://github.com/dobsontom/lately/commit/a6a4fc2a3f08a92a4270e39f7ccf7553fd61e810))
* read changelogs in more places and formats ([6237b37](https://github.com/dobsontom/lately/commit/6237b376daf5e374a082ec178ce73f327910d4e6))
* show in the title when an update is running ([90f8fc0](https://github.com/dobsontom/lately/commit/90f8fc05de2b6c44ccc4098945bc348cc7d63040))
* use clearer marks, wording, and help ([523f324](https://github.com/dobsontom/lately/commit/523f3243c7743dc131add058326089ea4b246020))


### Bug Fixes

* credit a step only with the changes it made ([77c7be6](https://github.com/dobsontom/lately/commit/77c7be6c3f8c31edf148d4db0cc062ee57237f8a))
* ignore colours in what commands in the config print ([1303320](https://github.com/dobsontom/lately/commit/130332064bb5596cf73dc11adc4cfc9332f68ce5))
* keep changes marked as new until they have been on screen ([a60d7e5](https://github.com/dobsontom/lately/commit/a60d7e519d7555de8f4387baa9cf8635d821b772))
* keep notes whole past a line that starts with an issue number ([e87a638](https://github.com/dobsontom/lately/commit/e87a6383d30510e6432dfbc873c6659637d8fb8c))
* run nothing from a new config until it has been read ([8293460](https://github.com/dobsontom/lately/commit/82934607dd419713b4e5c3e2695d286c1d8ff0a0))
* use a package's own tags in a repo it shares ([15930c9](https://github.com/dobsontom/lately/commit/15930c909f6863630787883d3258e4c13fa84624))


### Performance Improvements

* show the update tab from the first screen ([7af9097](https://github.com/dobsontom/lately/commit/7af909742386bdff7229c78fb6d7e1599d35c36c))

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
