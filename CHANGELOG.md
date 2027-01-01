# Changelog

## [0.4.2](https://github.com/dobsontom/lately/compare/v0.4.1...v0.4.2) (2027-01-01)


### Bug Fixes

* **ui:** say "last" beside the health check while it waits ([88caca0](https://github.com/dobsontom/lately/commit/88caca0746f7fa2a42ef8d922e15a3a7271a6662))
* **ui:** underline the version in release notes, not "Commits" ([30fafb5](https://github.com/dobsontom/lately/commit/30fafb5fcafa3d5b25101ea00ef5364b45718365))

## [0.4.1](https://github.com/dobsontom/lately/compare/v0.4.0...v0.4.1) (2027-01-01)


### Bug Fixes

* **ui:** recognise errors from Git, apt, pnpm, and others ([9516a47](https://github.com/dobsontom/lately/commit/9516a476f3927233d5e37d95797a9f53ae508e3c))

## [0.4.0](https://github.com/dobsontom/lately/compare/v0.3.2...v0.4.0) (2027-01-01)


### Features

* **starter-config:** add Bun ([f933b82](https://github.com/dobsontom/lately/commit/f933b82f4a6e018e1bde99bb12d13d27b0178eb9))
* **starter-config:** add Claude Code ([26f3529](https://github.com/dobsontom/lately/commit/26f3529c11698fef50ce9d72339d2b3210a15261))
* **starter-config:** add Claude Code plugins ([56af4bf](https://github.com/dobsontom/lately/commit/56af4bfd0a1e9d0f8bbd631b295c7dcafcd19c8e))
* **starter-config:** add Codex ([607880b](https://github.com/dobsontom/lately/commit/607880bc2ff792cff2c5d9f635466c30df1e994f))
* **starter-config:** add Deno ([0aecf40](https://github.com/dobsontom/lately/commit/0aecf40bd6f050486af07a08aa9996c93608b54f))
* **starter-config:** add Neovim plugins ([7f03b2d](https://github.com/dobsontom/lately/commit/7f03b2d0c76695570549b0f38dfe9dba3d9533cd))
* **starter-config:** add Neovim's built-in plugin manager ([a063151](https://github.com/dobsontom/lately/commit/a063151d8fa662a82b59d8c2b224cb9bd182f8e9))
* **starter-config:** add opencode ([02f2911](https://github.com/dobsontom/lately/commit/02f29115870fe217fc74dc3f2bad103d22a4f5b6))
* **starter-config:** add pipx ([53ffb5c](https://github.com/dobsontom/lately/commit/53ffb5cf0924e78502168818416cca79b928afcf))
* **starter-config:** add pnpm ([0d5f0da](https://github.com/dobsontom/lately/commit/0d5f0dabf1d4da5cb35b11f6003ee0db97506d09))
* **starter-config:** add Rust ([ea1c6c3](https://github.com/dobsontom/lately/commit/ea1c6c3341252493a853d7b0bbf7d86cc65f8305))
* **starter-config:** add uv's Python versions ([bdbef77](https://github.com/dobsontom/lately/commit/bdbef773a8b8ebb977c202218f5ac23079de4715))
* **starter-config:** add VS Code extensions ([1ed2f24](https://github.com/dobsontom/lately/commit/1ed2f24198fa8011062988766a6ab28750f8cec2))
* **starter-config:** list Homebrew's casks ([ad86bde](https://github.com/dobsontom/lately/commit/ad86bdebc9e83e494151d26fe3f9b2d218a5920d))


### Bug Fixes

* **starter-config:** check your config for a VS Code extension's own name ([e4c2455](https://github.com/dobsontom/lately/commit/e4c2455bc29b874dbbe35b6ca8d9010ca24a429f))
* **starter-config:** fail the Claude Code plugins step when they can't be listed ([38e229d](https://github.com/dobsontom/lately/commit/38e229d06257a9789d085c3489ea8ac6458eca48))
* **starter-config:** fail the lazy.nvim step when a plugin fails ([1ad43e6](https://github.com/dobsontom/lately/commit/1ad43e6407fadfbb60412c4c7fef94e7cc1fb0c0))
* **starter-config:** find tmux plugins in ~/.config, and fail when one fails ([0cebbce](https://github.com/dobsontom/lately/commit/0cebbce1a23befddf0ce464a13997b27274c8e2d))
* **starter-config:** leave npm itself out of npm's update ([9778089](https://github.com/dobsontom/lately/commit/9778089a64f61acfaac3d86637ed1b50baecc1e0))
* **starter-config:** run other updates after Homebrew's ([87e1035](https://github.com/dobsontom/lately/commit/87e1035a533f8e38a9f2f9591e5a94e99a443377))
* **ui:** keep early errors in a failed step's summary ([72803ef](https://github.com/dobsontom/lately/commit/72803ef2b226eb87b509487fffbae8e893b4723f))
* **ui:** show npm's own warnings and errors ([69df7ee](https://github.com/dobsontom/lately/commit/69df7eedc8bf0ac0f92a8b46181c7e4b5110a2e1))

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
