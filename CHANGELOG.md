## [Unreleased]

### Features

* **mcp:** add opt-in reference validation and client-side 1Password delegation for stdio servers (#699)

* **mcp:** add opt-in HTTP and stdio initialization diagnostics with redacted JSON reports (#692)

* **epic-686:** trusted, reproducible cross-agent configuration platform ([#686](https://github.com/dallay/agentsync/issues/686))
  * `agentsync audit` — static security analyzer for skills and plugins with credential detection, fetch-and-execute patterns, file traversal, and MCP privilege checks
  * `agentsync skill test` — offline skill quality validation with frontmatter, references, path escape, and bundle integrity checks
  * `agentsync profile` — composable configuration profiles with merge, precedence, and cycle detection
  * `agentsync lock` — deterministic environment lockfile with SHA-256 hashes and drift detection
  * `agentsync policy` — versioned policy packs for team-defined configuration rules
  * Cross-agent capability adapters for 10 agents (Claude, Copilot, Codex, Gemini, Cursor, OpenCode, VS Code, Windsurf, Cline, Roo)
  * Safe import of native agent/MCP configuration with reviewable diffs
  * `agentsync mcp search` — bounded official registry search, redacted JSON metadata and disabled TOML proposals for review (#692)
  * Secret reference integration with `${ENV_NAME}` syntax, redaction, and plaintext detection
  * Context budget analysis with token estimation and duplicate guidance detection
  * Configuration explorer data API for tree visualization and profile comparison
  * GitHub Action for CI/CD integrity checks
  * ADRs for ResolvedConfiguration contract and secret handling

### Changed

* `BoundedTraversal::traverse` returns success when its callback stops early; symlinks and unsupported entries remain traversal errors.

## [1.58.0](https://github.com/dallay/agentsync/compare/v1.57.0...v1.58.0) (2027-01-01)


### Features

* add non-destructive init merge, import bootstrapping, and apply warnings ([#881](https://github.com/dallay/agentsync/issues/881)) ([ad19a1e](https://github.com/dallay/agentsync/commit/ad19a1e5042eaceff07069c1246308a08f7aa93f))
* **apm:** inspect locked revisions and compare manifest provenance offline ([#873](https://github.com/dallay/agentsync/issues/873)) ([49cd432](https://github.com/dallay/agentsync/commit/49cd4329fbe21d4066231b11a1d15a3ec9f18e25))
* **apm:** inspect Microsoft APM manifests offline ([#871](https://github.com/dallay/agentsync/issues/871)) ([c01824a](https://github.com/dallay/agentsync/commit/c01824aebfcdc842bfdd6e9e351fc0f59d0944b0))
* **apm:** preview and export reviewed target manifests offline ([#915](https://github.com/dallay/agentsync/issues/915)) ([e989519](https://github.com/dallay/agentsync/commit/e9895197b7b876a4c106507df7b0435986ac3209))
* **apm:** preview packages from explicit GitHub marketplaces ([#900](https://github.com/dallay/agentsync/issues/900)) ([834ed07](https://github.com/dallay/agentsync/commit/834ed07fed2010443f3189138ca9eae4f92b9330))
* **ci:** add optional offline checks and redacted SARIF to validation action ([#892](https://github.com/dallay/agentsync/issues/892)) ([bec034d](https://github.com/dallay/agentsync/commit/bec034d069c9bbc82ec12796701c6c0131c7b138))
* **ci:** validate clean checkouts with a pinned AgentSync composite action ([#869](https://github.com/dallay/agentsync/issues/869)) ([ed30277](https://github.com/dallay/agentsync/commit/ed302778c7aa7d7e63056a2e462122f959f59c07))
* **mcp:** diagnose opt-in HTTP and stdio initialization ([#891](https://github.com/dallay/agentsync/issues/891)) ([80d5252](https://github.com/dallay/agentsync/commit/80d5252edd9cd6e9b280de4c56fd27e8d2d57945))
* **mcp:** validate secret references and delegate stdio secrets to 1Password ([#893](https://github.com/dallay/agentsync/issues/893)) ([2a8db28](https://github.com/dallay/agentsync/commit/2a8db289b39af467e4b581beb345ecd1923e06c8))
* **plugins:** select individual skills from native collections ([#888](https://github.com/dallay/agentsync/issues/888)) ([5d73a9c](https://github.com/dallay/agentsync/commit/5d73a9c3f6fc0650f5bc44f35ccd09b48db12ece))
* **policy:** support inherited organizational policy packs ([#899](https://github.com/dallay/agentsync/issues/899)) ([bfdaeb8](https://github.com/dallay/agentsync/commit/bfdaeb81c20a93b27dd42fcd33d6a52de22a0a13))


### Bug Fixes

* **ci:** align Makefile workspace filter, docs, and JS CI checks ([#898](https://github.com/dallay/agentsync/issues/898)) ([a0aad4a](https://github.com/dallay/agentsync/commit/a0aad4a212bf772eb218c832188121eeb6c0d9c5))
* **docs:** define adaptive light-dark() theme tokens for light mode ([#878](https://github.com/dallay/agentsync/issues/878)) ([998737e](https://github.com/dallay/agentsync/commit/998737eb61922ba730d8f7c3b5de31e15f5d20e6))
* **docs:** make scrollable code blocks and tables keyboard-focusable ([#909](https://github.com/dallay/agentsync/issues/909)) ([5031086](https://github.com/dallay/agentsync/commit/5031086ab486c7c90dd39c329e07d52619f93ca9))
* **docs:** restore persistent underline on footer copyright link ([#908](https://github.com/dallay/agentsync/issues/908)) ([bc3926f](https://github.com/dallay/agentsync/commit/bc3926faff636fcc1d1512ebfb2f2e4ef3819629))
* **gitignore:** validate gitdir and commondir targets in local mode ([#911](https://github.com/dallay/agentsync/issues/911)) ([f71ee5c](https://github.com/dallay/agentsync/commit/f71ee5cc026937fea4b81413a979e864c9a900f5))
* **import:** reject symlinks and enforce project root containment ([#879](https://github.com/dallay/agentsync/issues/879)) ([6e1a905](https://github.com/dallay/agentsync/commit/6e1a90546fde1c34f7e9626a8cf9cd0ec691108e))
* **init:** confine init file operations with capability directory handles ([#883](https://github.com/dallay/agentsync/issues/883)) ([38369a7](https://github.com/dallay/agentsync/commit/38369a7c3f968fa701e6f55965db18511f504494))
* **mcp:** guard strict probes and inspect effective server bindings ([#896](https://github.com/dallay/agentsync/issues/896)) ([9fc5985](https://github.com/dallay/agentsync/commit/9fc5985b2134465a3ae30e30ef036dc5cfa25708))
* **npm:** export programmatic main and split CLI entry point ([#897](https://github.com/dallay/agentsync/issues/897)) ([3fc6871](https://github.com/dallay/agentsync/commit/3fc68711f0baea08d9eb28af1b193ea4a0c25f17))
* **plugins:** enforce project boundary and no-symlink checks on local sources ([#880](https://github.com/dallay/agentsync/issues/880)) ([5c8fbfd](https://github.com/dallay/agentsync/commit/5c8fbfd6627a23a09b6c858396ca92f1d01b3d57))
* **skills:** enforce MAX_ARCHIVE_ENTRIES during tar.gz extraction ([#910](https://github.com/dallay/agentsync/issues/910)) ([d7a75d4](https://github.com/dallay/agentsync/commit/d7a75d4d2a1bd218b83969346a57c88626bd2563))
* **skills:** reject symlinks and enforce project root containment ([#912](https://github.com/dallay/agentsync/issues/912)) ([1ae1021](https://github.com/dallay/agentsync/commit/1ae10215c3d167afa59612e010128d41aa4b727d))


### Performance

* **linker:** update managed symlink ownership records incrementally ([#886](https://github.com/dallay/agentsync/issues/886)) ([06b8ed5](https://github.com/dallay/agentsync/commit/06b8ed527e187b61fc968daf5360ecd91face94a))
* **mcp:** run probes concurrently with shared HTTP client ([#913](https://github.com/dallay/agentsync/issues/913)) ([b73b18e](https://github.com/dallay/agentsync/commit/b73b18e6f94644d72073b30b3213f4f91d9eb03c))
* **skills:** fetch GitHub skill trees and batch installs concurrently ([#882](https://github.com/dallay/agentsync/issues/882)) ([20fb07f](https://github.com/dallay/agentsync/commit/20fb07ff10b1281aecb0b8f927b37783ea3cd18a))
* skip unchanged symlink intents and batch intent log flushes ([#887](https://github.com/dallay/agentsync/issues/887)) ([a5485ba](https://github.com/dallay/agentsync/commit/a5485ba913b8ba87d627559f1fb147f1a8322e97))


### Documentation

* define offline Microsoft APM interoperability boundaries ([#870](https://github.com/dallay/agentsync/issues/870)) ([e57684b](https://github.com/dallay/agentsync/commit/e57684b4148ffa2a48f792ecafec79855189be58))


### Code Refactoring

* **marketplace:** extract shared internal marketplace catalog module ([#916](https://github.com/dallay/agentsync/issues/916)) ([b5491c2](https://github.com/dallay/agentsync/commit/b5491c2be4ac70baac7994a8f30ec9efda354511))
* remove dead helpers, unused parameter, and stale dead_code lints ([#905](https://github.com/dallay/agentsync/issues/905)) ([c93b9cf](https://github.com/dallay/agentsync/commit/c93b9cf213f90d8343388fe0f091d75eff7dde45))
* replace lazy_static and is-terminal with std APIs ([#904](https://github.com/dallay/agentsync/issues/904)) ([de49a9f](https://github.com/dallay/agentsync/commit/de49a9f25f1a6f0a38b9ddf098eb964e77a6a984))


### Continuous Integration

* consolidate native macOS ARM64 and Windows CI runners ([#876](https://github.com/dallay/agentsync/issues/876)) ([7a9ddf1](https://github.com/dallay/agentsync/commit/7a9ddf1dbf3c9f2604bac62b9de6c10020e5b9e5))
* **release:** consolidate macOS builds and add tag recovery ([#894](https://github.com/dallay/agentsync/issues/894)) ([e37e670](https://github.com/dallay/agentsync/commit/e37e6701f8fdcfcb44ba8aa842fc8d33a8e93144))


### Tests

* **ci:** expose symlink diagnostics on failure ([#901](https://github.com/dallay/agentsync/issues/901)) ([1b41fdc](https://github.com/dallay/agentsync/commit/1b41fdc66a52b9dc3954de80338e905d5d152914))
* **docs:** add Playwright browser E2E suite and PR CI workflow ([#917](https://github.com/dallay/agentsync/issues/917)) ([19b86dc](https://github.com/dallay/agentsync/commit/19b86dc137a2082715c57110d126a12d4d740739))
* **mcp:** isolate per-agent ownership fixtures ([#885](https://github.com/dallay/agentsync/issues/885)) ([42eb54f](https://github.com/dallay/agentsync/commit/42eb54f040f5de26ecd9d80f53ba6660aead8c09))


### Chores

* delete obsolete release version scripts ([#903](https://github.com/dallay/agentsync/issues/903)) ([20b9a9d](https://github.com/dallay/agentsync/commit/20b9a9d717afe698de19c97bb462a566323b4087))
* **deps:** update cargo dependencies ([#914](https://github.com/dallay/agentsync/issues/914)) ([2728653](https://github.com/dallay/agentsync/commit/272865383c3029313074901ece2f12ffb2c513aa))
* **deps:** update dependency ubuntu to v26 ([#895](https://github.com/dallay/agentsync/issues/895)) ([0bc012b](https://github.com/dallay/agentsync/commit/0bc012ba406f032871f0b41ed3f626208d24c4b4))
* **deps:** update rust docker tag to v1.101 ([#890](https://github.com/dallay/agentsync/issues/890)) ([8200f1e](https://github.com/dallay/agentsync/commit/8200f1e68e4c55af886d39cbe0989e316177d8ae))
* **hooks:** add JS, TS, docs, and MCP drift checks to lefthook ([#902](https://github.com/dallay/agentsync/issues/902)) ([b750b1c](https://github.com/dallay/agentsync/commit/b750b1cc10fb24198c8272aebdf00a1778cdf50c))

## [1.57.0](https://github.com/dallay/agentsync/compare/v1.56.0...v1.57.0) (2026-12-29)


### Features

* **adapters:** add versioned field-level adapter reports ([#843](https://github.com/dallay/agentsync/issues/843)) ([f46ac4b](https://github.com/dallay/agentsync/commit/f46ac4b1add9967f0eaa96411b864a5be9eae3e6))
* **adapters:** generate versioned native agent definitions ([#845](https://github.com/dallay/agentsync/issues/845)) ([94760ff](https://github.com/dallay/agentsync/commit/94760ff6e620992bb064edaf6724046bfea1a497))
* add agentsync import CLI and init wizard MCP migration ([#852](https://github.com/dallay/agentsync/issues/852)) ([e9084ac](https://github.com/dallay/agentsync/commit/e9084acfea649eff4a972cb4be37722dab5a5156))
* add agentsync import CLI and init wizard MCP migration ([#853](https://github.com/dallay/agentsync/issues/853)) ([5680144](https://github.com/dallay/agentsync/commit/5680144299dac98564df528f0cfd96ed1bfc643c))
* add format-aware CLI error chain renderer ([#851](https://github.com/dallay/agentsync/issues/851)) ([203b476](https://github.com/dallay/agentsync/commit/203b476e2f9ae4232bb1752a3953cc41245b498c))
* add per-agent MCP overrides and apply CLI flags ([#855](https://github.com/dallay/agentsync/issues/855)) ([4427111](https://github.com/dallay/agentsync/commit/4427111d7309bd09625dfe21d5272b072002b332))
* **lock:** verify profile-aware project inputs and plugin pins offline ([#840](https://github.com/dallay/agentsync/issues/840)) ([189e8ce](https://github.com/dallay/agentsync/commit/189e8ce9c61e2725b2cc85b089b29d89957a4c58))
* **mcp:** add per-agent MCP overrides and apply CLI flags ([#854](https://github.com/dallay/agentsync/issues/854)) ([e1320b4](https://github.com/dallay/agentsync/commit/e1320b41e001288f942ecfb0340095b9999ad136))
* **mcp:** diagnose ownership conflicts and repair verified configurations ([#844](https://github.com/dallay/agentsync/issues/844)) ([eb27b8a](https://github.com/dallay/agentsync/commit/eb27b8ac6ecef3641fe447108dfc1c974ca67759))
* **mcp:** search the official registry and preview disabled remote entries ([#858](https://github.com/dallay/agentsync/issues/858)) ([363ecfb](https://github.com/dallay/agentsync/commit/363ecfb4ceeddd128d1406b53e2d68f81cac8712))
* **policy:** validate versioned policy packs against active profiles ([#841](https://github.com/dallay/agentsync/issues/841)) ([eff569f](https://github.com/dallay/agentsync/commit/eff569f45b2867a2a8c05d4d44159cc26436e044))


### Bug Fixes

* **ci:** fix cache delete URL and 404 reporting in cleanup-cache.yml ([#847](https://github.com/dallay/agentsync/issues/847)) ([e54ccac](https://github.com/dallay/agentsync/commit/e54ccac2406cb33615560833c30e83aa11689944))
* **ci:** gate release-please and publishing jobs on dry_run input ([#848](https://github.com/dallay/agentsync/issues/848)) ([64cada5](https://github.com/dallay/agentsync/commit/64cada5c264ac29475c5a7c0908d00d889e9f509))
* **deps:** update fontsource monorepo to v6 ([#857](https://github.com/dallay/agentsync/issues/857)) ([783262a](https://github.com/dallay/agentsync/commit/783262a88c1808a3f5eb9ac4b4cf5749c192deea))
* **mcp:** harden ownership recovery retries ([#856](https://github.com/dallay/agentsync/issues/856)) ([bc78eca](https://github.com/dallay/agentsync/commit/bc78ecaba53c0821d7648d13a556abe1c7688454))
* **mcp:** preserve unmanaged Codex servers during merge ([#838](https://github.com/dallay/agentsync/issues/838)) ([f92ea3f](https://github.com/dallay/agentsync/commit/f92ea3f5d0c33522a62953f2b5ae6cca54e35a30))


### Continuous Integration

* add JS, TypeScript, and docs validation jobs to ci.yml ([#850](https://github.com/dallay/agentsync/issues/850)) ([c6942e1](https://github.com/dallay/agentsync/commit/c6942e176512aa4d3ee018567991cbb696f82ed0))
* remove leftover Windows diagnostic steps from CI ([#849](https://github.com/dallay/agentsync/issues/849)) ([f5ce820](https://github.com/dallay/agentsync/commit/f5ce82097ddbc64f29ed65732140bf1156581d5b))
* restrict push triggers to main and add PR concurrency cancellation ([#846](https://github.com/dallay/agentsync/issues/846)) ([15e29bd](https://github.com/dallay/agentsync/commit/15e29bdb1bdd020bc9d79c6534ac125b6bf6067e))


### Tests

* **secrets:** verify ADR-002 across CLI outputs and record maintainer acceptance ([#839](https://github.com/dallay/agentsync/issues/839)) ([645a6f0](https://github.com/dallay/agentsync/commit/645a6f09864f1d90e1da54bbf7485b62bb68448e))


### Chores

* **deps:** update cargo dependencies ([#842](https://github.com/dallay/agentsync/issues/842)) ([2d9af50](https://github.com/dallay/agentsync/commit/2d9af5025709cfe01479e3fb948cb2964c8900f1))
* **deps:** update github actions ([#836](https://github.com/dallay/agentsync/issues/836)) ([7d851c1](https://github.com/dallay/agentsync/commit/7d851c12b4ede9d10c67aefe1d2d5bab21783705))
* **deps:** update semantic-release monorepo ([#819](https://github.com/dallay/agentsync/issues/819)) ([9c9d274](https://github.com/dallay/agentsync/commit/9c9d274ec1ba28ee845cb858dc57ad963d41bebd))

## [1.56.0](https://github.com/dallay/agentsync/compare/v1.55.0...v1.56.0) (2026-12-25)


### Features

* add profile-aware configuration resolution ([#831](https://github.com/dallay/agentsync/issues/831)) ([4b2e38e](https://github.com/dallay/agentsync/commit/4b2e38e544036a1ec8c74b98d12d7fe33c81695a))
* complete Release 1 and ratify ADR-002 ([#814](https://github.com/dallay/agentsync/issues/814)) ([b63065a](https://github.com/dallay/agentsync/commit/b63065a287ea437fe800f0bc606789aeb17746fc))
* **skill:** add offline skill validation ([#809](https://github.com/dallay/agentsync/issues/809)) ([07fdd08](https://github.com/dallay/agentsync/commit/07fdd0833deedf80224f7263309aacc0ab179fa6))


### Bug Fixes

* **docs:** verify AgentSync in Google Search Console ([#827](https://github.com/dallay/agentsync/issues/827)) ([140cbc7](https://github.com/dallay/agentsync/commit/140cbc7175cb645d9d2648dfc2fa01062cbe9f68))


### Documentation

* **seo:** add a curated llms.txt index ([#828](https://github.com/dallay/agentsync/issues/828)) ([1e7ca43](https://github.com/dallay/agentsync/commit/1e7ca438dbbc8e946ebcf14ca708da1e6cb06a34))


### Tests

* **ci:** isolate gitignore ownership fixtures ([#834](https://github.com/dallay/agentsync/issues/834)) ([485d5be](https://github.com/dallay/agentsync/commit/485d5be1a1b2e830dc4aa1d2279730ca09c57472))


### Chores

* **deps:** temporarily secure svgo selector dependencies ([#833](https://github.com/dallay/agentsync/issues/833)) ([ff72ad1](https://github.com/dallay/agentsync/commit/ff72ad10cfdda81d6b7d8317effe51cd1f34295e))
* **deps:** update actions/create-github-app-token digest to acaece7 ([#823](https://github.com/dallay/agentsync/issues/823)) ([b2be3f6](https://github.com/dallay/agentsync/commit/b2be3f6e2b25474f9cefbf201d23e71a909997d7))
* **deps:** update actions/upload-pages-artifact digest to 184611a ([#821](https://github.com/dallay/agentsync/issues/821)) ([aff0392](https://github.com/dallay/agentsync/commit/aff0392113e94a02a6b6de0c508dd3fc972a8268))
* **deps:** update alpine docker tag to v3.25 ([#808](https://github.com/dallay/agentsync/issues/808)) ([52368f6](https://github.com/dallay/agentsync/commit/52368f6feeea3e00719ae6f861e12d2103d6bd84))
* **deps:** update cargo dependencies ([#810](https://github.com/dallay/agentsync/issues/810)) ([847ac02](https://github.com/dallay/agentsync/commit/847ac0281b923e2929ab2a93e354b8acf128f1ab))
* **deps:** update cargo dependencies ([#825](https://github.com/dallay/agentsync/issues/825)) ([df82c08](https://github.com/dallay/agentsync/commit/df82c08c6db33ebd06f0447e492916ab0116b78a))
* **deps:** update codecov/codecov-action digest to 84b9289 ([#832](https://github.com/dallay/agentsync/issues/832)) ([6c19ef2](https://github.com/dallay/agentsync/commit/6c19ef2d1191cd0e8d1fb6ff9c5e1f58db1da7df))
* **deps:** update dependency @astrojs/starlight to v0.43.3 ([#815](https://github.com/dallay/agentsync/issues/815)) ([7576150](https://github.com/dallay/agentsync/commit/7576150fded3b476b6e291e50d9550188709cc0e))
* **deps:** update dependency @dallay/agentsync to v1.54.0 ([#826](https://github.com/dallay/agentsync/issues/826)) ([24d70c8](https://github.com/dallay/agentsync/commit/24d70c8ee9857674218a3ef8358aff051afdea75))
* **deps:** update dependency @iconify/json to v2.2.569 ([#817](https://github.com/dallay/agentsync/issues/817)) ([61f5913](https://github.com/dallay/agentsync/commit/61f59133195f45ff1d2530d63751391b3ce59bc3))
* **deps:** update dependency astro to v7.5.1 ([#816](https://github.com/dallay/agentsync/issues/816)) ([41d538d](https://github.com/dallay/agentsync/commit/41d538dbae27a410657fbdbb8b263b7a1a5c6253))
* **deps:** update dependency lefthook to v2.3.2 ([#811](https://github.com/dallay/agentsync/issues/811)) ([066f63c](https://github.com/dallay/agentsync/commit/066f63cdabe27d71668e502af4e97107620ec853))
* **deps:** update dependency unplugin-icons to v24.0.1 ([#818](https://github.com/dallay/agentsync/issues/818)) ([2f1e7a7](https://github.com/dallay/agentsync/commit/2f1e7a79adc25f3c479a717da5dab1d4f919e8b2))
* **deps:** update devdependencies ([#822](https://github.com/dallay/agentsync/issues/822)) ([8d52f4e](https://github.com/dallay/agentsync/commit/8d52f4e1e5944e41df52348ca56a920e62c86d75))
* **deps:** update github actions ([#813](https://github.com/dallay/agentsync/issues/813)) ([8bad23a](https://github.com/dallay/agentsync/commit/8bad23adda635f2d4deb1afaa703fea71056eaeb))
* **deps:** update github actions ([#824](https://github.com/dallay/agentsync/issues/824)) ([4ef0288](https://github.com/dallay/agentsync/commit/4ef0288627a80072388fb29f8b573d2dae0a1c15))
* **deps:** update node.js to v26.15.1 ([#829](https://github.com/dallay/agentsync/issues/829)) ([ad8dd9c](https://github.com/dallay/agentsync/commit/ad8dd9c1c0b77f63e4f36c034e700c75956b0119))
* **deps:** update sonarsource/sonarqube-scan-action action to v9 ([#830](https://github.com/dallay/agentsync/issues/830)) ([76f568b](https://github.com/dallay/agentsync/commit/76f568bd484105a25af8f079bf8324fb5817bf4a))
* **npm:** use Bun for wrapper type checking ([#820](https://github.com/dallay/agentsync/issues/820)) ([3308194](https://github.com/dallay/agentsync/commit/330819486e44b125311e648002d1aba32649695b))

## [1.55.0](https://github.com/dallay/agentsync/compare/v1.54.0...v1.55.0) (2026-12-14)


### Features

* add native configuration support for coding agents ([#799](https://github.com/dallay/agentsync/issues/799)) ([882c476](https://github.com/dallay/agentsync/commit/882c4765dca3afb5348602eb598046662498f07e))
* add native Kiro configuration support ([#803](https://github.com/dallay/agentsync/issues/803)) ([71726a8](https://github.com/dallay/agentsync/commit/71726a8d252b839044b4a0cd5265efc8eb116e14))
* **kimi:** add native Kimi Code CLI support ([#802](https://github.com/dallay/agentsync/issues/802)) ([bdd8e33](https://github.com/dallay/agentsync/commit/bdd8e331d20eb46243368e6401c04a41746fbbc9))
* **opencode:** sync custom agents and commands ([#795](https://github.com/dallay/agentsync/issues/795)) ([dcddaa4](https://github.com/dallay/agentsync/commit/dcddaa4a15cada93ec3b1e803fef141aa87b313b))


### Bug Fixes

* address Kiro review findings ([#804](https://github.com/dallay/agentsync/issues/804)) ([c7474fc](https://github.com/dallay/agentsync/commit/c7474fc78cf516cb09e1130d8799c01e65b3839e))
* address OpenCode review findings ([#796](https://github.com/dallay/agentsync/issues/796)) ([36d6c3e](https://github.com/dallay/agentsync/commit/36d6c3e8bafc6f589e41bc389eafbda2b22f9cb5))
* address PR [#806](https://github.com/dallay/agentsync/issues/806) review feedback ([#807](https://github.com/dallay/agentsync/issues/807)) ([34e28c1](https://github.com/dallay/agentsync/commit/34e28c1ee10cae6f5de7ed38c4899c13db5bf893))
* complete resolved configuration security review ([#806](https://github.com/dallay/agentsync/issues/806)) ([676e465](https://github.com/dallay/agentsync/commit/676e4655444242b42c574090f2aa25ada9ec8f0c))
* **deps:** update dependency @astrojs/starlight to ^0.43.0 ([#767](https://github.com/dallay/agentsync/issues/767)) ([ad45e49](https://github.com/dallay/agentsync/commit/ad45e4917eb1d7847280b5c7dbbd62e7b860b521))
* repair stale skill catalog sources ([#780](https://github.com/dallay/agentsync/issues/780)) ([369cbe6](https://github.com/dallay/agentsync/commit/369cbe6b007da5f225a408596b6124b2b05c6750))


### Documentation

* record ratified ADRs [#701](https://github.com/dallay/agentsync/issues/701) and [#702](https://github.com/dallay/agentsync/issues/702) ([#805](https://github.com/dallay/agentsync/issues/805)) ([dc507ea](https://github.com/dallay/agentsync/commit/dc507eaabd2c5f22330cb7db849a32717281234e))


### Chores

* configure just tasks and E2E port ([#794](https://github.com/dallay/agentsync/issues/794)) ([9dbd19e](https://github.com/dallay/agentsync/commit/9dbd19e342403df39a56f80b3818733e950aaefd))
* **deps:** update dependency @iconify/json to v2.2.568 ([#798](https://github.com/dallay/agentsync/issues/798)) ([288f1fa](https://github.com/dallay/agentsync/commit/288f1fa9594086b4325a13fe0e36a646b29ec03c))
* **deps:** update dependency astro to v7.5.0 ([#800](https://github.com/dallay/agentsync/issues/800)) ([eed9080](https://github.com/dallay/agentsync/commit/eed9080c51fde7a1654bdb4e94fa1c96969753c5))
* **deps:** update dependency sharp to v0.35.6 ([#773](https://github.com/dallay/agentsync/issues/773)) ([7058b85](https://github.com/dallay/agentsync/commit/7058b8525a6c4c7b441f562560e08c29649d08ae))
* **deps:** update dtolnay/rust-toolchain digest to d915a31 ([#797](https://github.com/dallay/agentsync/issues/797)) ([206ef51](https://github.com/dallay/agentsync/commit/206ef51094e503ef9c6058095a4b9c04e200659f))
* **deps:** update fontsource monorepo to v5.3.1 ([#801](https://github.com/dallay/agentsync/issues/801)) ([bf1fb04](https://github.com/dallay/agentsync/commit/bf1fb04e8a346b8009c9b4ac8d441bbf1513fcf8))

## [1.54.0](https://github.com/dallay/agentsync/compare/v1.53.2...v1.54.0) (2026-12-11)


### Features

* **audit:** harden static security auditing ([#758](https://github.com/dallay/agentsync/issues/758)) ([d61d5c9](https://github.com/dallay/agentsync/commit/d61d5c90ea97822febfe03f41412ca60eb739da6))
* implement AgentSync Next epic [#686](https://github.com/dallay/agentsync/issues/686) ([#755](https://github.com/dallay/agentsync/issues/755)) ([79c80db](https://github.com/dallay/agentsync/commit/79c80db464e90a07b8d399694b8e9e8a872b8fe8))
* **mcp:** add Junie project MCP configuration ([#776](https://github.com/dallay/agentsync/issues/776)) ([336d02d](https://github.com/dallay/agentsync/commit/336d02d6a397b64af42cd72af1f18b311785f212))


### Bug Fixes

* **ci:** use token-enabled semantic workflow ([064c476](https://github.com/dallay/agentsync/commit/064c476fb312e91419e834dedbfe1cd745fab471))
* **gitignore:** ignore Grok project directory ([#777](https://github.com/dallay/agentsync/issues/777)) ([2504fe5](https://github.com/dallay/agentsync/commit/2504fe517ebeb3c67566fa42a314d48d98fbf6b5))
* **renovate:** use supported npm manager for pnpm rules ([#757](https://github.com/dallay/agentsync/issues/757)) ([18b4d58](https://github.com/dallay/agentsync/commit/18b4d5890589889940467ae23195e0b5ff9ac15f))


### Chores

* **ci:** harden GitHub Actions permissions ([#778](https://github.com/dallay/agentsync/issues/778)) ([e0af75a](https://github.com/dallay/agentsync/commit/e0af75a709eaffee0586beab81d53ff155f1d081))
* **deps:** update actions/create-github-app-token digest to f418cff ([#759](https://github.com/dallay/agentsync/issues/759)) ([b8797bf](https://github.com/dallay/agentsync/commit/b8797bf4727561aa8cb9a8c964b719df4c92b352))
* **deps:** update dependency @biomejs/biome to v2.6.8 ([#760](https://github.com/dallay/agentsync/issues/760)) ([be39d33](https://github.com/dallay/agentsync/commit/be39d33762316ae12933d1d962a934521fe37f83))
* **deps:** update dependency @dallay/agentsync to v1.53.2 ([#764](https://github.com/dallay/agentsync/issues/764)) ([451b570](https://github.com/dallay/agentsync/commit/451b570a4449e81929a2846a1450e4502f181f8f))
* **deps:** update dependency @iconify/json to v2.2.560 ([#761](https://github.com/dallay/agentsync/issues/761)) ([b36de7e](https://github.com/dallay/agentsync/commit/b36de7e46d7b557109f6a26b920b186c000de278))
* **deps:** update dependency @iconify/json to v2.2.564 ([#770](https://github.com/dallay/agentsync/issues/770)) ([cd61e40](https://github.com/dallay/agentsync/commit/cd61e403a39982195ea1e3c3684901bc8c2a6269))
* **deps:** update dependency astro to v7.4.13 ([#762](https://github.com/dallay/agentsync/issues/762)) ([a17f1a9](https://github.com/dallay/agentsync/commit/a17f1a9b4bd6296aceb97744750175856dfe7a04))
* **deps:** update dependency starlight-theme-black to v0.7.2 ([#763](https://github.com/dallay/agentsync/issues/763)) ([400b053](https://github.com/dallay/agentsync/commit/400b05354726dac2a1b019cd654331b137964cb8))
* **deps:** update github actions ([#766](https://github.com/dallay/agentsync/issues/766)) ([49fea1f](https://github.com/dallay/agentsync/commit/49fea1f60d65907b14715b14dc57823aae340c36))
* **deps:** update node.js to v26.14.0 ([#771](https://github.com/dallay/agentsync/issues/771)) ([24cbf12](https://github.com/dallay/agentsync/commit/24cbf1279df2bb33a9352e6a5e3ed94f9beeac7e))
* **deps:** update rust docker tag to v1.100 ([#765](https://github.com/dallay/agentsync/issues/765)) ([c774308](https://github.com/dallay/agentsync/commit/c774308b0f648d589d8b209c12242c99ed3bc9c1))
* **renovate:** persist dependency dashboard label ([#769](https://github.com/dallay/agentsync/issues/769)) ([77f9ad8](https://github.com/dallay/agentsync/commit/77f9ad84fde9adfb3429c9c9641aba8fc9104a94))

## [1.42.6](https://github.com/dallay/agentsync/compare/v1.42.5...v1.42.6) (2026-04-14)


### Bug Fixes

* unify -p flag across all commands and document skill update version requirement ([#348](https://github.com/dallay/agentsync/issues/348)) ([b1598c8](https://github.com/dallay/agentsync/commit/b1598c85c7fd3d5e652b2b221e4a9be743c3a4df))


### Performance

* optimize destination template expansion and improve cache consistency ([#343](https://github.com/dallay/agentsync/issues/343)) ([3f43ba9](https://github.com/dallay/agentsync/commit/3f43ba9858cbcfce44d1b73358535d8586458091))


### Documentation

* update skills guide to reflect catalog-driven detection engine ([#341](https://github.com/dallay/agentsync/issues/341)) ([698fe7f](https://github.com/dallay/agentsync/commit/698fe7fc5d56f886867e623d63e90e2aab353bc8))


### Chores

* **deps:** bump rand in the cargo group across 1 directory ([#345](https://github.com/dallay/agentsync/issues/345)) ([c8a6877](https://github.com/dallay/agentsync/commit/c8a68778d1308d2d9c797db51ce697c02169757a))
* **deps:** lock file maintenance ([#339](https://github.com/dallay/agentsync/issues/339)) ([ff355dc](https://github.com/dallay/agentsync/commit/ff355dcea9fecf689c0e205b5fed24b494546632))

## [1.53.2](https://github.com/dallay/agentsync/compare/v1.53.1...v1.53.2) (2026-11-23)


### Bug Fixes

* **ci:** replace deprecated app-id with client-id in create-github-app-token ([#753](https://github.com/dallay/agentsync/issues/753)) ([e22802a](https://github.com/dallay/agentsync/commit/e22802a5ea6041f414456f064a4d9a5d12581e51))
* **ci:** update common-actions pin to fix secrets context parse error ([f6c2c6d](https://github.com/dallay/agentsync/commit/f6c2c6d7093d99f1ef51513fef4efd3571458788)), closes [#744](https://github.com/dallay/agentsync/issues/744)
* **deps:** update dependency unplugin-icons to v24 ([#737](https://github.com/dallay/agentsync/issues/737)) ([0326d74](https://github.com/dallay/agentsync/commit/0326d747c61d62f2a2b386c349c1667f414b6d3a))


### Chores

* add cargo dependency cooldown ([#747](https://github.com/dallay/agentsync/issues/747)) ([027d0e3](https://github.com/dallay/agentsync/commit/027d0e3d62eb56f35cf25dfd00a80eb5814975a6))
* **coderabbit:** add auto_review exclusions for bots and WIP PRs ([#754](https://github.com/dallay/agentsync/issues/754)) ([4ea5a2d](https://github.com/dallay/agentsync/commit/4ea5a2d340fc3356ddb8c0377cd2007f33a6e107))
* **deps:** lock file maintenance ([#738](https://github.com/dallay/agentsync/issues/738)) ([45b0f8e](https://github.com/dallay/agentsync/commit/45b0f8e99c4417d086b72339b315b10c933dd714))
* **deps:** update cargo dependencies ([#731](https://github.com/dallay/agentsync/issues/731)) ([71135a2](https://github.com/dallay/agentsync/commit/71135a2d7ff3941e3a90f71aaf70f5421b41a117))
* **deps:** update dependency @astrojs/starlight to v0.42.10 ([#741](https://github.com/dallay/agentsync/issues/741)) ([c3bc612](https://github.com/dallay/agentsync/commit/c3bc612abbd65e647838ee36f1f883b64d2eb252))
* **deps:** update dependency @astrojs/starlight to v0.42.9 ([#732](https://github.com/dallay/agentsync/issues/732)) ([560ac6c](https://github.com/dallay/agentsync/commit/560ac6c329a711d7581203871fe5c3e66ba9f4f4))
* **deps:** update dependency @biomejs/biome to v2.6.5 ([#733](https://github.com/dallay/agentsync/issues/733)) ([52a7877](https://github.com/dallay/agentsync/commit/52a787784b7624ba19d89dd518b4b2697dd5631d))
* **deps:** update dependency @biomejs/biome to v2.6.7 ([#742](https://github.com/dallay/agentsync/issues/742)) ([af9dc5b](https://github.com/dallay/agentsync/commit/af9dc5bd6d4a0f3305f31155274462570108ea5c))
* **deps:** update dependency @dallay/agentsync to v1.53.1 ([#750](https://github.com/dallay/agentsync/issues/750)) ([b1309c6](https://github.com/dallay/agentsync/commit/b1309c6830f9b61bd7240e32664110e566d5a60b))
* **deps:** update dependency @iconify/json to v2.2.553 ([#734](https://github.com/dallay/agentsync/issues/734)) ([ccb4cc4](https://github.com/dallay/agentsync/commit/ccb4cc48576a655fe7b26fc8a4f2fc3392997acf))
* **deps:** update dependency @iconify/json to v2.2.555 ([#748](https://github.com/dallay/agentsync/issues/748)) ([77c574c](https://github.com/dallay/agentsync/commit/77c574c8c3fa6b59be73e7f31fe7562c61a47593))
* **deps:** update dependency astro to v7.4.11 ([#751](https://github.com/dallay/agentsync/issues/751)) ([788c825](https://github.com/dallay/agentsync/commit/788c82560b245aafab1a65ab9c355952c72692af))
* **deps:** update github actions ([#735](https://github.com/dallay/agentsync/issues/735)) ([93d14ea](https://github.com/dallay/agentsync/commit/93d14eac502b151ddc156a750afc84dbc1c423e4))
* **deps:** update node.js to v26 ([#736](https://github.com/dallay/agentsync/issues/736)) ([29307df](https://github.com/dallay/agentsync/commit/29307dfb5cd2aa9e49a8b75f659980eb264d93e6))
* **deps:** update node.js to v26.13.1 ([#746](https://github.com/dallay/agentsync/issues/746)) ([b6bc19a](https://github.com/dallay/agentsync/commit/b6bc19aaff85520cb57c13d62672f39844b3843f))
* **deps:** update pnpm-lock.yaml to match package.json ([#740](https://github.com/dallay/agentsync/issues/740)) ([6ee3962](https://github.com/dallay/agentsync/commit/6ee3962c85f03075fe8bc2b1a80ba78f1f44d78c))
* **deps:** update rust crate zip to v9.5.1 ([#743](https://github.com/dallay/agentsync/issues/743)) ([906a5ec](https://github.com/dallay/agentsync/commit/906a5ec3d4ecbb01d188018b492f7a30b98d040c))

## [1.53.1](https://github.com/dallay/agentsync/compare/v1.53.0...v1.53.1) (2026-11-09)


### Bug Fixes

* **deps:** update rust crate serde-saphyr to v2 ([#730](https://github.com/dallay/agentsync/issues/730)) ([28b7896](https://github.com/dallay/agentsync/commit/28b7896ce0174210741742f5b2bf4fa1650b73d1))


### Performance

* **skills:** eliminate string allocations in zip path extraction ([#727](https://github.com/dallay/agentsync/issues/727)) ([6d4375a](https://github.com/dallay/agentsync/commit/6d4375a25879dac4170962486de3105352ab6939))


### Documentation

* document gitignore local option and --gitignore-local flag ([#724](https://github.com/dallay/agentsync/issues/724)) ([8134eaf](https://github.com/dallay/agentsync/commit/8134eaf7641d9ddb875125906f8cd8c3a373517a))


### Chores

* **deps:** update cargo dependencies ([#725](https://github.com/dallay/agentsync/issues/725)) ([95de5d2](https://github.com/dallay/agentsync/commit/95de5d2631d408c93fe4dcc490526bce5885d300))
* **deps:** update dependency @astrojs/starlight to v0.42.8 ([#717](https://github.com/dallay/agentsync/issues/717)) ([30aed90](https://github.com/dallay/agentsync/commit/30aed9082db619b808bb05e7dea5aee41e63d116))
* **deps:** update dependency @biomejs/biome to v2.6.4 ([#726](https://github.com/dallay/agentsync/issues/726)) ([609197e](https://github.com/dallay/agentsync/commit/609197efeacae862498c76cb0dc177e5ecc3afdb))
* **deps:** update dependency @dallay/agentsync to v1.52.3 ([#718](https://github.com/dallay/agentsync/issues/718)) ([a2ac5a1](https://github.com/dallay/agentsync/commit/a2ac5a16d69af52faed4390f41454f7959a3f81e))
* **deps:** update dependency @iconify/json to v2.2.552 ([#723](https://github.com/dallay/agentsync/issues/723)) ([bfdb1be](https://github.com/dallay/agentsync/commit/bfdb1be573ee614f8c6a72bbe23935c47ee63318))
* **deps:** update dependency astro to v7.4.4 ([#722](https://github.com/dallay/agentsync/issues/722)) ([07ffc4b](https://github.com/dallay/agentsync/commit/07ffc4bb8d95c3ec263b1990406cc0e8123d5a06))
* **deps:** update dependency astro to v7.4.7 ([#729](https://github.com/dallay/agentsync/issues/729)) ([5aedaac](https://github.com/dallay/agentsync/commit/5aedaac81af136223e02f4f234b2ea8cc3834469))
* **deps:** update node.js to v24.22.2 ([#719](https://github.com/dallay/agentsync/issues/719)) ([1d1c609](https://github.com/dallay/agentsync/commit/1d1c609fb95cf224f2c8fbec5a98e481170ceee9))

## [1.53.0](https://github.com/dallay/agentsync/compare/v1.52.3...v1.53.0) (2026-10-30)


### Features

* add read-only agent configuration inspect ([#706](https://github.com/dallay/agentsync/issues/706)) ([bdaf77a](https://github.com/dallay/agentsync/commit/bdaf77aaf0ab1491b2a9ed6ea0da46557683d54d))
* **skill:** add read-only installed skill inventory ([#705](https://github.com/dallay/agentsync/issues/705)) ([d407550](https://github.com/dallay/agentsync/commit/d4075505c95634c8545114c36b5867567e63ddcb))


### Bug Fixes

* update libz-sys security advisory ([#716](https://github.com/dallay/agentsync/issues/716)) ([6fd9d3d](https://github.com/dallay/agentsync/commit/6fd9d3dd5041d1248ca1e32b66468190845f6018))


### Documentation

* add Spanish documentation localization ([#712](https://github.com/dallay/agentsync/issues/712)) ([94ef940](https://github.com/dallay/agentsync/commit/94ef94003159c3ce5e478fe9f133785da50ad47d))
* improve navigation and configuration recipes ([#711](https://github.com/dallay/agentsync/issues/711)) ([75fca22](https://github.com/dallay/agentsync/commit/75fca221399b4e4b35fd6fa7c1fc5d22c4c547bd))


### Chores

* **deps:** bump the npm_and_yarn group across 1 directory with 2 updates ([#709](https://github.com/dallay/agentsync/issues/709)) ([17901db](https://github.com/dallay/agentsync/commit/17901db7beb680e6d1e9067721f69e04648bd43f))
* **deps:** update dependency @dallay/agentsync to v1.52.2 ([#682](https://github.com/dallay/agentsync/issues/682)) ([571f05e](https://github.com/dallay/agentsync/commit/571f05e4e28c0ba34abe92b2c7f2701a8a9b4d60))
* **deps:** update dependency @iconify/json to v2.2.546 ([#707](https://github.com/dallay/agentsync/issues/707)) ([5114665](https://github.com/dallay/agentsync/commit/5114665278d16760ac5bd0633a325a280990de55))
* **deps:** update dependency @iconify/json to v2.2.548 ([#714](https://github.com/dallay/agentsync/issues/714)) ([9cfe667](https://github.com/dallay/agentsync/commit/9cfe667315be7788671bfed153a02198ed1639f9))
* **deps:** update dependency astro to v7.4.1 ([#708](https://github.com/dallay/agentsync/issues/708)) ([3bead1e](https://github.com/dallay/agentsync/commit/3bead1e5f0f2c769dab9e7429aae09aef13e2159))
* **deps:** update dependency astro to v7.4.2 ([#715](https://github.com/dallay/agentsync/issues/715)) ([dd4e491](https://github.com/dallay/agentsync/commit/dd4e491eacc62df3be689c7a2e747cf4cb5c96f8))
* **deps:** update node.js to v24.22.1 ([#710](https://github.com/dallay/agentsync/issues/710)) ([7657654](https://github.com/dallay/agentsync/commit/7657654ea2a5205bc3427889f30b7498760aee6e))
* **deps:** update rust crate tokio to v1.54.1 ([#703](https://github.com/dallay/agentsync/issues/703)) ([3255013](https://github.com/dallay/agentsync/commit/3255013012431ab3df969b0678c356953324c403))

## [1.52.3](https://github.com/dallay/agentsync/compare/v1.52.2...v1.52.3) (2026-10-22)


### Bug Fixes

* **deps:** patch smol-toml and postcss-selector-parser advisories ([#684](https://github.com/dallay/agentsync/issues/684)) ([9ab916e](https://github.com/dallay/agentsync/commit/9ab916ef59e4d2398ecd6549a4eced5570e420d7))
* **gitignore:** match symlinked skills directories ([#683](https://github.com/dallay/agentsync/issues/683)) ([619d28e](https://github.com/dallay/agentsync/commit/619d28e04d26fd3b016abf4d69b3ba6703fd72b7))


### Chores

* **deps:** update dependency astro to v7.4.0 ([#679](https://github.com/dallay/agentsync/issues/679)) ([ceee57c](https://github.com/dallay/agentsync/commit/ceee57c881d7c020bc610f6656d9dda979522e95))

## [1.52.2](https://github.com/dallay/agentsync/compare/v1.52.1...v1.52.2) (2026-10-18)


### Chores

* **deps:** update actions/create-github-app-token digest to 64ab729 ([#670](https://github.com/dallay/agentsync/issues/670)) ([697954a](https://github.com/dallay/agentsync/commit/697954aa5e0c4b53676fdc9b802bd4a85737722e))
* **deps:** update agentsync to v1.52.0 ([#674](https://github.com/dallay/agentsync/issues/674)) ([036561a](https://github.com/dallay/agentsync/commit/036561acd8a217647639b42e247c7c5418b8981d))
* **deps:** update cargo dependencies ([#678](https://github.com/dallay/agentsync/issues/678)) ([f435a21](https://github.com/dallay/agentsync/commit/f435a215c79735b1a589cbf06ad8d8b6903d3605))
* **deps:** update dependency @astrojs/starlight to v0.42.6 ([#673](https://github.com/dallay/agentsync/issues/673)) ([cadbf93](https://github.com/dallay/agentsync/commit/cadbf934892ade1064ed53dbf1e91ca2ab871304))
* **deps:** update dependency @iconify/json to v2.2.543 ([#677](https://github.com/dallay/agentsync/issues/677)) ([e6c8f70](https://github.com/dallay/agentsync/commit/e6c8f70d078aa026a0c2e50ae58849a4e8ae7933))
* **deps:** update dependency lefthook to v2.2.2 ([#675](https://github.com/dallay/agentsync/issues/675)) ([32c264e](https://github.com/dallay/agentsync/commit/32c264eaa42717b00675dd649649818777601b9c))
* **deps:** update dtolnay/rust-toolchain digest to 683b588 ([#671](https://github.com/dallay/agentsync/issues/671)) ([659ddf6](https://github.com/dallay/agentsync/commit/659ddf60ddd3ff9823479be5eb33544a7ab701a0))
* **deps:** update node.js to v24.22.0 ([#676](https://github.com/dallay/agentsync/issues/676)) ([3b59a2a](https://github.com/dallay/agentsync/commit/3b59a2a254e1e67fd47b969d02fdfbe012c9bf55))

## [1.52.1](https://github.com/dallay/agentsync/compare/v1.52.0...v1.52.1) (2026-10-16)


### Bug Fixes

* migrate to zip v9 handling fallible file names ([#668](https://github.com/dallay/agentsync/issues/668)) ([9a5cd4a](https://github.com/dallay/agentsync/commit/9a5cd4a9d09c0a7e48d48bf5b2772d2767378c11))
* update cap-std and cap-fs-ext to v4 together ([#669](https://github.com/dallay/agentsync/issues/669)) ([85b5138](https://github.com/dallay/agentsync/commit/85b51383e8e480bb655d0cb030ff59956f893dcd))
* update quinn-proto to 0.11.19 and rustls to 0.23.46 to resolve RUSTSEC advisories ([#667](https://github.com/dallay/agentsync/issues/667)) ([4fa2156](https://github.com/dallay/agentsync/commit/4fa2156c51a47104d5c7125b3cf3d3da2d015fc8))


### Documentation

* revalidate repo-scoped marketplace behavior for Claude and Codex ([#567](https://github.com/dallay/agentsync/issues/567)) ([#662](https://github.com/dallay/agentsync/issues/662)) ([14a325c](https://github.com/dallay/agentsync/commit/14a325c7754f288c3f1c5506b4e27696449447e8))


### Chores

* **deps:** update dependency astro to v7.3.8 ([#666](https://github.com/dallay/agentsync/issues/666)) ([add7ac1](https://github.com/dallay/agentsync/commit/add7ac11df2077c9899b5d24d39dcd9b5025a04b))
* **deps:** update dtolnay/rust-toolchain digest to e2a55d2 ([#664](https://github.com/dallay/agentsync/issues/664)) ([2885ead](https://github.com/dallay/agentsync/commit/2885ead5aa257cf84da77ace45e0ab258be58be6))
* **deps:** update github actions ([#665](https://github.com/dallay/agentsync/issues/665)) ([8fb3d4f](https://github.com/dallay/agentsync/commit/8fb3d4ff9927832988d80dd02cf02b840d9f615f))

## [1.52.0](https://github.com/dallay/agentsync/compare/v1.51.0...v1.52.0) (2026-10-10)


### Features

* add local gitignore mode to write to .git/info/exclude ([#659](https://github.com/dallay/agentsync/issues/659)) ([18a10f0](https://github.com/dallay/agentsync/commit/18a10f0a780117b2804ec4d5c5774a0f5e4c184a))
* add revert command restoring pre-apply state ([#632](https://github.com/dallay/agentsync/issues/632)) ([37e0087](https://github.com/dallay/agentsync/commit/37e0087aabfe69eec50fbe52f002a63fb868bb4d))
* remove managed MCP servers on revert keeping user servers ([#633](https://github.com/dallay/agentsync/issues/633)) ([b79ba75](https://github.com/dallay/agentsync/commit/b79ba75d3954fe551be13144d467696c879ecb4a))
* restore nested-glob orphans and add format round-trip tests ([#657](https://github.com/dallay/agentsync/issues/657)) ([521d067](https://github.com/dallay/agentsync/commit/521d0677302fdf2b57040d7b69fa7d0b7e7ba1b8))


### Bug Fixes

* **deps:** update dependency @astrojs/starlight to ^0.42.0 ([#616](https://github.com/dallay/agentsync/issues/616)) ([c361c99](https://github.com/dallay/agentsync/commit/c361c997f57f9933769c602561f07c5e284f3ada))
* **deps:** update rust crate dirs to v7 ([#614](https://github.com/dallay/agentsync/issues/614)) ([9ad51f4](https://github.com/dallay/agentsync/commit/9ad51f44048b8a9f003a4f7848370deb0f4089b8))
* harden gitignore and archive URL handling per security audit ([#629](https://github.com/dallay/agentsync/issues/629)) ([e62806c](https://github.com/dallay/agentsync/commit/e62806c7791f3d0e30a5e9cbce55d745b610c3c0))
* restrict generated file permissions ([#661](https://github.com/dallay/agentsync/issues/661)) ([3be8edc](https://github.com/dallay/agentsync/commit/3be8edc91ab77df373b4bc95941a1855770989de))
* **security:** prevent cross-platform backslash path traversal in symlink destinations ([#638](https://github.com/dallay/agentsync/issues/638)) ([ee1be6e](https://github.com/dallay/agentsync/commit/ee1be6e0eb9e38e04c177560c5c3b30baa8ec990))


### Performance

* zero-allocation agent identifier normalization and filtering ([#640](https://github.com/dallay/agentsync/issues/640)) ([250ffc7](https://github.com/dallay/agentsync/commit/250ffc79d2e17617a013ef94f148bc25f6aea636))


### Documentation

* add Ahrefs analytics script to landing/docs site ([#609](https://github.com/dallay/agentsync/issues/609)) ([e0d145e](https://github.com/dallay/agentsync/commit/e0d145ef44784bb222b630bacb4ee045935e01f3))
* add DeepWiki badge to README ([#627](https://github.com/dallay/agentsync/issues/627)) ([7e2fcf6](https://github.com/dallay/agentsync/commit/7e2fcf6a68f64f0d5b563a6f21df9d9b8e615cd1))
* add missing native MCP agents zcode and minimax to configuration reference ([#637](https://github.com/dallay/agentsync/issues/637)) ([2ed8dea](https://github.com/dallay/agentsync/commit/2ed8dea9299726cccaecd53d503dc91f31168d64))
* resize mascot image in README ([#618](https://github.com/dallay/agentsync/issues/618)) ([a994f98](https://github.com/dallay/agentsync/commit/a994f98b4d7f88735c129e254ccbf698fe983b2d))
* update MCP agent paths in specification for consistency ([3171f32](https://github.com/dallay/agentsync/commit/3171f32792e78393e854bfdc11b3932b056abd16))


### Tests

* fix TCP connection reset in test spawn_http_server ([#622](https://github.com/dallay/agentsync/issues/622)) ([cfc8e11](https://github.com/dallay/agentsync/commit/cfc8e11c71f62fd9ae6faecdc309be5c07c93f55))
* isolate Windows quarantine tests ([#645](https://github.com/dallay/agentsync/issues/645)) ([3df91b6](https://github.com/dallay/agentsync/commit/3df91b66d7ecd20da1379ce818d4fc4d6dc20118))


### Chores

* **deps:** bump the npm_and_yarn group across 1 directory with 2 updates ([#619](https://github.com/dallay/agentsync/issues/619)) ([4560d77](https://github.com/dallay/agentsync/commit/4560d77bfa9bfffe83b504880530824be6ffc189))
* **deps:** bump undici in the npm_and_yarn group across 1 directory ([#623](https://github.com/dallay/agentsync/issues/623)) ([94bff18](https://github.com/dallay/agentsync/commit/94bff18fc589708925a361fc29e18c8f332a3aa3))
* **deps:** update cargo dependencies ([#613](https://github.com/dallay/agentsync/issues/613)) ([6c3de59](https://github.com/dallay/agentsync/commit/6c3de5913798a10db001dac0f6ff65ff4d0edd7d))
* **deps:** update cargo dependencies ([#636](https://github.com/dallay/agentsync/issues/636)) ([64638e0](https://github.com/dallay/agentsync/commit/64638e011313d92991db891875ab790030f35f6f))
* **deps:** update dependency @astrojs/starlight to v0.42.5 ([#642](https://github.com/dallay/agentsync/issues/642)) ([ab35a63](https://github.com/dallay/agentsync/commit/ab35a63ea117595a998b0a095fa9b8a4119f25b0))
* **deps:** update dependency @dallay/agentsync to v1.51.0 ([#620](https://github.com/dallay/agentsync/issues/620)) ([796bb38](https://github.com/dallay/agentsync/commit/796bb38168631effb1fcebe0040718f499c1bd6b))
* **deps:** update dependency @iconify/json to v2.2.533 ([#617](https://github.com/dallay/agentsync/issues/617)) ([98cc951](https://github.com/dallay/agentsync/commit/98cc951a7a16fb4e5754feb28f978799a7252af3))
* **deps:** update dependency @iconify/json to v2.2.535 ([#625](https://github.com/dallay/agentsync/issues/625)) ([1a93bf2](https://github.com/dallay/agentsync/commit/1a93bf2255f135c93d38386fb51d766b4763ab4a))
* **deps:** update dependency @iconify/json to v2.2.537 ([#639](https://github.com/dallay/agentsync/issues/639)) ([e21f9d0](https://github.com/dallay/agentsync/commit/e21f9d0cd19e40f0584025b6fdce62a6822ac955))
* **deps:** update dependency @iconify/json to v2.2.539 ([#658](https://github.com/dallay/agentsync/issues/658)) ([7b909ea](https://github.com/dallay/agentsync/commit/7b909ea6e862f3bb70233625655ae12db4d5f66a))
* **deps:** update dependency astro to v7.3.5 ([#621](https://github.com/dallay/agentsync/issues/621)) ([cf463c2](https://github.com/dallay/agentsync/commit/cf463c293d1f7a752397a7eee15a5d167b1db906))
* **deps:** update dependency pnpm to v12 ([#615](https://github.com/dallay/agentsync/issues/615)) ([499ba76](https://github.com/dallay/agentsync/commit/499ba76b3cafa23af69492bd6c86d33e9c6efa6c))
* **deps:** update dependency sharp to v0.35.5 ([#624](https://github.com/dallay/agentsync/issues/624)) ([1835033](https://github.com/dallay/agentsync/commit/18350338edefd1b5dffe3a6ef47709001c68a3cc))
* **deps:** update devdependencies ([#643](https://github.com/dallay/agentsync/issues/643)) ([539b6c6](https://github.com/dallay/agentsync/commit/539b6c631f0faec111eda68a7b076e5252bb273e))
* **deps:** update dtolnay/rust-toolchain digest to 02cb101 ([#612](https://github.com/dallay/agentsync/issues/612)) ([dd583fe](https://github.com/dallay/agentsync/commit/dd583fe6ff3f5bc55666b726b213ebd60367ad8e))
* **deps:** update dtolnay/rust-toolchain digest to 7e38f4b ([#628](https://github.com/dallay/agentsync/issues/628)) ([9f74ded](https://github.com/dallay/agentsync/commit/9f74dedc85406e3ba653461b2f453f0ba3e849b7))
* **deps:** update github actions ([#626](https://github.com/dallay/agentsync/issues/626)) ([9e45c89](https://github.com/dallay/agentsync/commit/9e45c89ccce77ebb468e2ec2f3a7ec00bc7e04f0))
* **deps:** update github actions ([#656](https://github.com/dallay/agentsync/issues/656)) ([bdc15b9](https://github.com/dallay/agentsync/commit/bdc15b9e6a82df4bbe5b8be6252ebc886309e60c))
* **deps:** update rust docker tag to v1.99 ([#641](https://github.com/dallay/agentsync/issues/641)) ([2544c2b](https://github.com/dallay/agentsync/commit/2544c2bdd8bf886c165116000a6d767ee40fd6d5))
* **renovate:** assign PRs created by Renovate to [@yacosta738](https://github.com/yacosta738) ([#611](https://github.com/dallay/agentsync/issues/611)) ([0a4080f](https://github.com/dallay/agentsync/commit/0a4080f4eabd284896e8338bc30a21644b9a4d71))
* update .gitignore to include new agent files and remove backups ([c842eb1](https://github.com/dallay/agentsync/commit/c842eb16b887f66696d37a204ea4528dd868f215))

## [1.51.0](https://github.com/dallay/agentsync/compare/v1.50.2...v1.51.0) (2026-09-24)


### Features

* **docs:** V2 landing page — mechanism-first hero and narrative flow ([#607](https://github.com/dallay/agentsync/issues/607)) ([26c0610](https://github.com/dallay/agentsync/commit/26c06107573c401141fcc63e40b18e3d928f4e16))

## [1.50.2](https://github.com/dallay/agentsync/compare/v1.50.1...v1.50.2) (2026-09-23)


### Documentation

* add troubleshooting guide for install and version conflicts ([#605](https://github.com/dallay/agentsync/issues/605)) ([4b2573d](https://github.com/dallay/agentsync/commit/4b2573d15069aaddc60d82a2f646b63c856097d0))

## [1.50.1](https://github.com/dallay/agentsync/compare/v1.50.0...v1.50.1) (2026-09-23)


### Performance

* memoize skill catalog baseline and use binary search for approved skill ids ([#589](https://github.com/dallay/agentsync/issues/589)) ([ab0f3b5](https://github.com/dallay/agentsync/commit/ab0f3b5ab0d689daf05b3421e20b0c465e6be400))


### Chores

* **deps:** bump svgo in the npm_and_yarn group across 1 directory ([#603](https://github.com/dallay/agentsync/issues/603)) ([e3c407e](https://github.com/dallay/agentsync/commit/e3c407e94051cd0cd877ba3ad72fc8298f4e8712))

## [1.50.0](https://github.com/dallay/agentsync/compare/v1.49.1...v1.50.0) (2026-09-22)


### Features

* add deterministic plugin materialization ([#578](https://github.com/dallay/agentsync/issues/578)) ([182103f](https://github.com/dallay/agentsync/commit/182103fca811a25c57748b6d2a6b2ae346a0546c))
* add Z-Code and MiniMax support ([edfcf5f](https://github.com/dallay/agentsync/commit/edfcf5f3dd4933073347fc65cec703c680c4ae92))
* add Z-Code and MiniMax support ([#600](https://github.com/dallay/agentsync/issues/600)) ([c588bd6](https://github.com/dallay/agentsync/commit/c588bd6ec0f7455ff914531ceda209312cde3249))
* require approval for plugin MCP distribution ([#598](https://github.com/dallay/agentsync/issues/598)) ([f5154df](https://github.com/dallay/agentsync/commit/f5154dfa2411ccca3fd823946315f670b488e0e4))
* restore locked plugin snapshots on clean clone ([#597](https://github.com/dallay/agentsync/issues/597)) ([b2a338f](https://github.com/dallay/agentsync/commit/b2a338fe42758a501defc4e89d95a32c83a192c5))
* **skills:** use curated database skill sources ([#557](https://github.com/dallay/agentsync/issues/557)) ([7465d92](https://github.com/dallay/agentsync/commit/7465d920b6c801b17c232e551a954041890c60f9))


### Bug Fixes

* **ci:** restore deterministic catalog E2E source checkout ([#572](https://github.com/dallay/agentsync/issues/572)) ([2cad534](https://github.com/dallay/agentsync/commit/2cad5345959f9bc299bde34d176c90e4eb82a55f))
* **ci:** stabilize npm release and catalog e2e workflows ([#550](https://github.com/dallay/agentsync/issues/550)) ([c9a047f](https://github.com/dallay/agentsync/commit/c9a047f8f4e8537cd28a5e016521b5d7fe23bba0))
* harden repository plugin materialization ([#596](https://github.com/dallay/agentsync/issues/596)) ([4e768bd](https://github.com/dallay/agentsync/commit/4e768bd2b282854c38d55ac7bab8f98accc0ff77))
* **security:** enforce 10MB file size limit on config loading ([#588](https://github.com/dallay/agentsync/issues/588)) ([2459130](https://github.com/dallay/agentsync/commit/24591307e7b636c2455c7b5a19a72bd86e17ff1f))
* update h2 security patch ([b626f20](https://github.com/dallay/agentsync/commit/b626f20811ad97c537db3276dbc5f03ff07eaaeb))


### Documentation

* **sdd:** archive migrate-catalog-skills-phase1 change artifacts ([a790f58](https://github.com/dallay/agentsync/commit/a790f5897b6e4265f03c307c77df9c0515a6d1f4))
* **sdd:** record Phase 1 acceptance QA ([#560](https://github.com/dallay/agentsync/issues/560)) ([a77d9fe](https://github.com/dallay/agentsync/commit/a77d9fecadd8d58c06136c55c4e80f0ca3a75203))
* **sdd:** record Phase 1 verification evidence ([#559](https://github.com/dallay/agentsync/issues/559)) ([c7a2c22](https://github.com/dallay/agentsync/commit/c7a2c2254548c9b1dabdeea2030daabec24d4449))
* update CLI and configuration reference documentation ([#587](https://github.com/dallay/agentsync/issues/587)) ([9c06da4](https://github.com/dallay/agentsync/commit/9c06da451cf4878623d8a2802f714077f7136487))


### Continuous Integration

* fix Renovate dependency lookup failure in stale.yml ([#581](https://github.com/dallay/agentsync/issues/581)) ([7102a4d](https://github.com/dallay/agentsync/commit/7102a4d56da001b173bea6644179e31132242de9))
* **workflows:** trigger CI on stacked-PR branches ([#562](https://github.com/dallay/agentsync/issues/562)) ([97df9d2](https://github.com/dallay/agentsync/commit/97df9d27960fc5f9f8e98033f8d9c5ea67fca8b5))


### Tests

* add plugin acceptance harness ([65c8602](https://github.com/dallay/agentsync/commit/65c8602857f17933dcb756553c873921a294db8d))
* add plugin clean-clone acceptance harness ([#599](https://github.com/dallay/agentsync/issues/599)) ([cbe6e92](https://github.com/dallay/agentsync/commit/cbe6e92c6c95563c09e870015b29774cd9aa40db))
* **skills:** add Phase 1 CLI acceptance harness ([#558](https://github.com/dallay/agentsync/issues/558)) ([22e9122](https://github.com/dallay/agentsync/commit/22e91224d9972b84bde7fd1ec1c8ee4c33ac1044))


### Chores

* **deps:** group @dallay/agentsync updates in Renovate ([#554](https://github.com/dallay/agentsync/issues/554)) ([564c8f0](https://github.com/dallay/agentsync/commit/564c8f06798c746b36c1cea7d7b0dcc557d1a8c6))
* **deps:** lock file maintenance ([#553](https://github.com/dallay/agentsync/issues/553)) ([93f45d7](https://github.com/dallay/agentsync/commit/93f45d7e91f7215bafc5576791ea69ca38283ade))
* **deps:** lock file maintenance ([#565](https://github.com/dallay/agentsync/issues/565)) ([b4783aa](https://github.com/dallay/agentsync/commit/b4783aa93d1788aaae35f34837c652f19a9207ae))
* **deps:** update actions/deploy-pages digest to 368f825 ([#590](https://github.com/dallay/agentsync/issues/590)) ([99a0a7e](https://github.com/dallay/agentsync/commit/99a0a7e880478e4852647928b53c50d584417b24))
* **deps:** update codecov/codecov-action digest to 303a32d ([#601](https://github.com/dallay/agentsync/issues/601)) ([b8dd86c](https://github.com/dallay/agentsync/commit/b8dd86ca658d9d71992fc91d37a046799e48de4c))
* **deps:** update dependency @biomejs/biome to v2.5.10 ([#579](https://github.com/dallay/agentsync/issues/579)) ([d71ba7a](https://github.com/dallay/agentsync/commit/d71ba7a8bf388bc5b7dab0f197a171de26ca15ea))
* **deps:** update dependency @biomejs/biome to v2.5.7 ([#551](https://github.com/dallay/agentsync/issues/551)) ([c5235a4](https://github.com/dallay/agentsync/commit/c5235a4528b34b332b0ea21a79b2a77fd3957f84))
* **deps:** update dependency @biomejs/biome to v2.5.8 ([#563](https://github.com/dallay/agentsync/issues/563)) ([67d0dbf](https://github.com/dallay/agentsync/commit/67d0dbf936ce1364c8996bfe7beda68b16510f10))
* **deps:** update dependency @iconify/json to v2.2.518 ([#570](https://github.com/dallay/agentsync/issues/570)) ([fdc6375](https://github.com/dallay/agentsync/commit/fdc6375ed7bf05947297e5742157d7f7e08c0467))
* **deps:** update dependency @iconify/json to v2.2.530 ([#583](https://github.com/dallay/agentsync/issues/583)) ([e778d6c](https://github.com/dallay/agentsync/commit/e778d6cfb991391a58a060fad599619d0f1291ec))
* **deps:** update dependency astro to v7.2.4 ([#564](https://github.com/dallay/agentsync/issues/564)) ([8edd7a5](https://github.com/dallay/agentsync/commit/8edd7a57f5f92db493dcceed1ae6cd3b7adb2101))
* **deps:** update dependency sharp to v0.35.4 [security] ([#594](https://github.com/dallay/agentsync/issues/594)) ([95be4d3](https://github.com/dallay/agentsync/commit/95be4d35845fe529d6afd9d164c247fa517cf189))
* **deps:** update devdependencies ([#592](https://github.com/dallay/agentsync/issues/592)) ([c6982d1](https://github.com/dallay/agentsync/commit/c6982d156419c414d52b2242ff8f30e21fe9697e))
* **deps:** update dtolnay/rust-toolchain digest to 6c977a6 ([#568](https://github.com/dallay/agentsync/issues/568)) ([1200ec4](https://github.com/dallay/agentsync/commit/1200ec428be0a88d4ac5d601d8e145799846aeb8))
* **deps:** update github actions ([#566](https://github.com/dallay/agentsync/issues/566)) ([ea72eb5](https://github.com/dallay/agentsync/commit/ea72eb5135d68c8e30b16fd32a5f229dcea74738))
* **deps:** update github actions ([#584](https://github.com/dallay/agentsync/issues/584)) ([963b468](https://github.com/dallay/agentsync/commit/963b468747ba9c10fed1ba146762275968e58c89))
* **deps:** update node.js to v24.21.0 ([#582](https://github.com/dallay/agentsync/issues/582)) ([e828d25](https://github.com/dallay/agentsync/commit/e828d2548d6c46849b03d76ceb6f5222c7e008d0))
* **deps:** update rust crate toml_edit to 0.25.0 ([#580](https://github.com/dallay/agentsync/issues/580)) ([d7a6518](https://github.com/dallay/agentsync/commit/d7a6518a28acf409d5a7dd80c54b565aa3bd90ec))
* **deps:** update rust docker tag to v1.98 ([#571](https://github.com/dallay/agentsync/issues/571)) ([939af05](https://github.com/dallay/agentsync/commit/939af05f4ab919ec1ee3234190fbfa99e810248b))
* phase 1 ([1b49e6c](https://github.com/dallay/agentsync/commit/1b49e6cf52ff9c4c8f15717ee2861dc9c8497286))

## [1.49.1](https://github.com/dallay/agentsync/compare/v1.49.0...v1.49.1) (2026-08-11)


### Code Refactoring

* **network:** standardize HTTP operations on async reqwest ([#496](https://github.com/dallay/agentsync/issues/496)) ([#548](https://github.com/dallay/agentsync/issues/548)) ([1839fe0](https://github.com/dallay/agentsync/commit/1839fe06e02ada035d4323cb8ba60e1409789ef0))


### Chores

* **deps:** lock file maintenance ([#547](https://github.com/dallay/agentsync/issues/547)) ([50463af](https://github.com/dallay/agentsync/commit/50463affc81a6872b0b822503901c318e7fb3324))

## [1.49.0](https://github.com/dallay/agentsync/compare/v1.48.0...v1.49.0) (2026-08-11)


### Features

* **bench:** add dev-bench harness and linker sync baseline ([#498](https://github.com/dallay/agentsync/issues/498)) ([#540](https://github.com/dallay/agentsync/issues/540)) ([72ed37c](https://github.com/dallay/agentsync/commit/72ed37c0a98430260d36a9b38bd6807df22c5d74))


### Bug Fixes

* **ci:** fix dependabot-auto-merge secrets context error ([#528](https://github.com/dallay/agentsync/issues/528)) ([45e82ef](https://github.com/dallay/agentsync/commit/45e82ef2f1b1cefc51af3f78cd67b4bbdf46fa6e))
* **ci:** migrate build script approvals to allowBuilds for pnpm 11 ([bf0da8c](https://github.com/dallay/agentsync/commit/bf0da8c0345d54d09260084e73ed1008f302a079))
* **deps:** update dependency @astrojs/starlight to ^0.41.0 ([#517](https://github.com/dallay/agentsync/issues/517)) ([f8edef6](https://github.com/dallay/agentsync/commit/f8edef63fdd9ca1dd5202ea623a03748fc42f811))
* **docs:** remediate a11y audit findings in docs site ([#538](https://github.com/dallay/agentsync/issues/538)) ([6ac936f](https://github.com/dallay/agentsync/commit/6ac936f572efa95671f24dd21ad980149975b4e2))
* **security:** restrict file:// skill URLs to project root ([#529](https://github.com/dallay/agentsync/issues/529)) ([afbfba2](https://github.com/dallay/agentsync/commit/afbfba24406b5ef743d4d70557c0ec6aadf87c3e))


### Performance

* optimize nested project detection in workspaces ([#531](https://github.com/dallay/agentsync/issues/531)) ([d2f9c89](https://github.com/dallay/agentsync/commit/d2f9c8978968e54722b5ad474b9d3e0a9013fbe5))


### Documentation

* document missing skill registry subcommand and fix Starlight sidebar config ([#530](https://github.com/dallay/agentsync/issues/530)) ([69291af](https://github.com/dallay/agentsync/commit/69291afc795dd0289adf52f1d9d4deb37a4d773f))
* restructure documentation IA with sync types and status output ([#537](https://github.com/dallay/agentsync/issues/537)) ([cc3a40b](https://github.com/dallay/agentsync/commit/cc3a40b9f526a158d470ca3110c8e49d99d255fc))


### Tests

* **platform:** strengthen symlink and filesystem coverage across operating systems ([#526](https://github.com/dallay/agentsync/issues/526)) ([f9a78c0](https://github.com/dallay/agentsync/commit/f9a78c099a0f368f89a356451d469eef5ac37d93))


### Chores

* **deps:** lock file maintenance ([#524](https://github.com/dallay/agentsync/issues/524)) ([bf4d796](https://github.com/dallay/agentsync/commit/bf4d796e044bb74c82a973a3c1f7d4fbb034b755))
* **deps:** update actions/cache action to v6 ([#533](https://github.com/dallay/agentsync/issues/533)) ([d8ad66e](https://github.com/dallay/agentsync/commit/d8ad66e2144445b0ec45ba7ffa10d9825185d446))
* **deps:** update actions/checkout action to v7 ([#534](https://github.com/dallay/agentsync/issues/534)) ([e7e7501](https://github.com/dallay/agentsync/commit/e7e750170100c13877591099576f9d6da5792904))
* **deps:** update actions/checkout digest to d23441a ([#518](https://github.com/dallay/agentsync/issues/518)) ([c8544fc](https://github.com/dallay/agentsync/commit/c8544fcb86b6745e83f5925ce28dd2110cba154e))
* **deps:** update actions/setup-node action to v7 ([#535](https://github.com/dallay/agentsync/issues/535)) ([31918ff](https://github.com/dallay/agentsync/commit/31918ffc8e010452645297d47b64db7fe202a3f4))
* **deps:** update alpine docker tag to v3.24 ([#520](https://github.com/dallay/agentsync/issues/520)) ([a6a3c9f](https://github.com/dallay/agentsync/commit/a6a3c9f8106f847537c1a7c303398d1f9cee8fc7))
* **deps:** update cargo dependencies ([#521](https://github.com/dallay/agentsync/issues/521)) ([74b9890](https://github.com/dallay/agentsync/commit/74b98909e13ba7b6e9dd647dc196203f001e6589))
* **deps:** update codecov/codecov-action action to v7 ([#536](https://github.com/dallay/agentsync/issues/536)) ([581f3ae](https://github.com/dallay/agentsync/commit/581f3aef10b1e0a694b60d53e49d03386dc7c862))
* **deps:** update dtolnay/rust-toolchain digest to e97e2d8 ([#519](https://github.com/dallay/agentsync/issues/519)) ([9e8c19c](https://github.com/dallay/agentsync/commit/9e8c19c9354576c5b30550eeadf9f12b120a63bf))
* **deps:** update github actions ([#522](https://github.com/dallay/agentsync/issues/522)) ([86c756f](https://github.com/dallay/agentsync/commit/86c756f94a859bc5c719f51beb2feb931d3b5796))
* **deps:** update node.js to v24.19.0 ([#532](https://github.com/dallay/agentsync/issues/532)) ([7e50659](https://github.com/dallay/agentsync/commit/7e5065997f4f8212167b073d71ab8b45a6f8b405))
* **deps:** update rust docker tag to v1.97 ([#523](https://github.com/dallay/agentsync/issues/523)) ([3e8c8af](https://github.com/dallay/agentsync/commit/3e8c8afecb5fb21fba0d2c5bb2555a33b89d663b))

## [1.48.0](https://github.com/dallay/agentsync/compare/v1.47.0...v1.48.0) (2026-08-03)


### Features

* **skills:** add curated verifiable registry ([867f81d](https://github.com/dallay/agentsync/commit/867f81def083e0741388ea9d7f1d17f92460cf01))
* **skills:** add curated verifiable registry ([ebb2de5](https://github.com/dallay/agentsync/commit/ebb2de559d7284bb2e8dcfb8eaa427c6362f276c))


### Bug Fixes

* apply CodeRabbit auto-fixes ([a87ea06](https://github.com/dallay/agentsync/commit/a87ea06bd805d9843ac296380343dc3a195fab05))
* **cli:** handle current directory errors ([4321314](https://github.com/dallay/agentsync/commit/43213144551ba2fe9583a11726226b6a5f59b88e))
* **cli:** handle current directory errors ([d14c98b](https://github.com/dallay/agentsync/commit/d14c98b895b35bd5a2ccfe313a40ce8e210deae0))
* **deps:** update dependency starlight-theme-black to ^0.7.0 ([#502](https://github.com/dallay/agentsync/issues/502)) ([d83f3d2](https://github.com/dallay/agentsync/commit/d83f3d289a62ab1e58562c2713753e750c72bad4))
* **security:** harden curated registry validation ([bc641b2](https://github.com/dallay/agentsync/commit/bc641b2204a26ab9ccd58463f6f699f049e4c814))
* **tests:** preserve curated fixture line endings ([03aa222](https://github.com/dallay/agentsync/commit/03aa2225cbb884eb0f8c9bb9538d89f675342974))


### Code Refactoring

* **cli:** canonicalize output and MCP documentation ([#501](https://github.com/dallay/agentsync/issues/501)) ([8d20b08](https://github.com/dallay/agentsync/commit/8d20b082d1cf8f126b8e57af1f5a919573cc0d75))
* **linker:** establish focused module layout ([#506](https://github.com/dallay/agentsync/issues/506)) ([017f71d](https://github.com/dallay/agentsync/commit/017f71ddc5be203ed35f150ed90c9d86a0bf268e))


### Tests

* **cli:** cover project root resolution ([82cb302](https://github.com/dallay/agentsync/commit/82cb302cf4e5100b62ee853e28ea25041c157a3e))


### Chores

* **deps:** update dependency conventional-changelog-conventionalcommits to v10 ([#503](https://github.com/dallay/agentsync/issues/503)) ([64a2c18](https://github.com/dallay/agentsync/commit/64a2c18644c3506df8947e92acf99450a152ac30))
* **deps:** update dependency typescript to v7 ([#504](https://github.com/dallay/agentsync/issues/504)) ([6403223](https://github.com/dallay/agentsync/commit/64032230fdcceac3c7e3328fef614f0a3394aa8a))
* **deps:** update devdependencies ([a4dff2e](https://github.com/dallay/agentsync/commit/a4dff2e6ed88b600bf4744a3df1deb989f574405))
* **deps:** update devdependencies ([abed2bd](https://github.com/dallay/agentsync/commit/abed2bd72305452a6a68a02b35fee1a0daadab84))
* **deps:** update semantic-release monorepo ([#505](https://github.com/dallay/agentsync/issues/505)) ([a0eccc2](https://github.com/dallay/agentsync/commit/a0eccc2ee37b2c9b86fbcbd79b66f709d27ab866))
* harden Renovate updates against pnpm minimum release age violations ([18fdeb1](https://github.com/dallay/agentsync/commit/18fdeb13fdf8ab94e9cbf38bb40da3bec7002d67))
* Harden Renovate updates against pnpm minimum release age violations ([ea0fdc4](https://github.com/dallay/agentsync/commit/ea0fdc4c1b93e8c9fdbf1b939ebfcfe9e504c34d))
* **security:** remove semgrep suppressions ([199fd02](https://github.com/dallay/agentsync/commit/199fd020eef1050b8d589b1a0cc039a766a7e6ee))

## [1.47.0](https://github.com/dallay/agentsync/compare/v1.46.3...v1.47.0) (2026-08-02)


### Features

* add Claude Desktop MCP server syncing ([91900a9](https://github.com/dallay/agentsync/commit/91900a98ce2e8667929d5b3995a28543d6c12882))
* add Claude Desktop MCP server syncing ([2c1483e](https://github.com/dallay/agentsync/commit/2c1483e96f5435c092fc863b1ac94cbbeddafaf7))
* **init:** add --template flag and XDG user config template support ([7039eaa](https://github.com/dallay/agentsync/commit/7039eaa254183d1a5542895443bd86e99905aab9)), closes [#478](https://github.com/dallay/agentsync/issues/478)


### Bug Fixes

* address PR review feedback ([963c065](https://github.com/dallay/agentsync/commit/963c0654437f926b7f59d5718af5906149b9eed8))
* address second round of PR review feedback ([16aafaf](https://github.com/dallay/agentsync/commit/16aafaf523a748b750bc43ad1f2535b7eead5cc1))
* **ci:** update vulnerable deps and codecov action ([f27bf06](https://github.com/dallay/agentsync/commit/f27bf0659acb1f8584301674c1806306d1ad7e04))
* **deps:** update dependency sharp to ^0.35.0 [security] ([fa05a66](https://github.com/dallay/agentsync/commit/fa05a66310759ae64c6f623d1ed6ddc57836eb66))
* **deps:** update dependency sharp to ^0.35.0 [security] ([2a56fcd](https://github.com/dallay/agentsync/commit/2a56fcd236169d8285119f680223a227291f6558))
* **init:** eliminate env var race in resolve_user_config_path tests ([424fc16](https://github.com/dallay/agentsync/commit/424fc166ee443511341592b24b06b5e46b3d5fa4))
* **security:** harden skill ID validation and installation paths ([b719ccd](https://github.com/dallay/agentsync/commit/b719ccd44a9404c206d2d84740431c1cee9d887d))
* **security:** harden skill ID validation and installation paths ([517e39d](https://github.com/dallay/agentsync/commit/517e39d6ec6754ac37d8a8908e0ab395380e5cfe))
* **security:** prevent symlink following in skill updates ([c479ae4](https://github.com/dallay/agentsync/commit/c479ae430d2ea2a8b028551f57c2403b04e855e0))
* **security:** prevent symlink following in skill updates ([dea4ed8](https://github.com/dallay/agentsync/commit/dea4ed88dec0ed5a3ba3f650a499815105d29c86))


### Performance

* optimize linker caches, allocations, and NestedGlob discovery ([4bf3e6f](https://github.com/dallay/agentsync/commit/4bf3e6f46d84e96c5b0c7aaca10ffb85abff59ea))
* optimize linker caches, allocations, and NestedGlob discovery ([2344075](https://github.com/dallay/agentsync/commit/2344075178d0b6f7bbfd5fa389b6ab6dd5b600c3))
* optimize package.json dependency parsing ([aab87fc](https://github.com/dallay/agentsync/commit/aab87fcaac41b5f515993b0583b2499b72f6e4e6))
* optimize package.json dependency parsing ([f18ba7f](https://github.com/dallay/agentsync/commit/f18ba7f9130d15a5002c041a52b42641eacdcfa1))
* optimize technology detection performance and memory efficiency ([8dfc25f](https://github.com/dallay/agentsync/commit/8dfc25f1641fa7e8f73fd0e007f75db2662688be))
* Optimize technology detection performance and memory efficiency ([917bd11](https://github.com/dallay/agentsync/commit/917bd113e308603a9e4f61bd3c6976eb57d2be3b))


### Documentation

* add Claude Desktop to MCP guide and configuration reference ([21b437f](https://github.com/dallay/agentsync/commit/21b437fdf0dca55fcf24ce7b1f96638dc132a34f))
* **journal:** fix formatting in symlink vulnerability entry ([32b2754](https://github.com/dallay/agentsync/commit/32b2754871dfe8d034afec19ac1c0fed1c438da9))
* update technology detection markers and confidence logic ([32f527f](https://github.com/dallay/agentsync/commit/32f527f34d48db6cbe80ea147400a85edcd6eb62))


### Styles

* cargo fmt + update Cargo.lock with dirs dependency ([f05b110](https://github.com/dallay/agentsync/commit/f05b110266028b4f0befebc607568a9c1530cdeb))


### Code Refactoring

* **init:** address review findings ([6308c79](https://github.com/dallay/agentsync/commit/6308c79468f80a22269940b7a76a2da42efad856))
* **mcp:** harden config_path against misuse on global agents ([2197bd8](https://github.com/dallay/agentsync/commit/2197bd8a370191adae889c9450adc98e92bc108a))
* reduce cognitive complexity across 13 modules ([105c260](https://github.com/dallay/agentsync/commit/105c260cf8b464e6c4bf4dd7960ea0fbd67e4831))
* reduce cognitive complexity across 13 modules ([377ef4a](https://github.com/dallay/agentsync/commit/377ef4a9c6b81050beb4a551349b6b0d4101d8b4))


### Tests

* add unit tests to improve coverage on new code ([4e79990](https://github.com/dallay/agentsync/commit/4e7999020a7c28a2dc24c3f122672d866d9bd525))
* add unpack_zip/tar, doctor, and install coverage tests ([f13dc19](https://github.com/dallay/agentsync/commit/f13dc1903d8667193a3dffd186bcad63180b47a0))
* **security:** strengthen symlink skip assertion in update test ([c807735](https://github.com/dallay/agentsync/commit/c807735f47a83f7513bf9d005e8419c2ba80de04))


### Chores

* **deps:** bump the npm_and_yarn group across 4 directories with 5 updates ([830db56](https://github.com/dallay/agentsync/commit/830db56a558374928ffe21e1ef2e29fb51a0f158))
* **deps:** update dependency @iconify/json to v2.2.508 ([c350b77](https://github.com/dallay/agentsync/commit/c350b7739a970096268d986475aec08e4a5de632))
* **deps:** update dependency @iconify/json to v2.2.508 ([ae6a673](https://github.com/dallay/agentsync/commit/ae6a67347fd68311b72b5dc9b3d32a3ad83a2a8e))
* fix biome formatting in GitHub rulesets ([ea39d6a](https://github.com/dallay/agentsync/commit/ea39d6a19c22179cbf4f032be6a939445ba409f3))
* migrate biome schema to 2.4.15 and fix lint issues ([a499745](https://github.com/dallay/agentsync/commit/a499745918123cedb4bf5549c7907f5202a94e54))

## [1.46.3](https://github.com/dallay/agentsync/compare/v1.46.2...v1.46.3) (2026-05-26)


### Bug Fixes

* remove audit dependency from e2e jobs to unblock merge queue ([b864f09](https://github.com/dallay/agentsync/commit/b864f0945edb67701c1a2ff9057c3cfc45edfe97))
* remove audit dependency from e2e jobs to unblock merge queue ([897bd06](https://github.com/dallay/agentsync/commit/897bd06944623b64cc9e28e58a60a482af781b78))


### Chores

* **deps:** update actions/create-github-app-token digest to bcd2ba4 ([3feb9aa](https://github.com/dallay/agentsync/commit/3feb9aa05ad459edbeb8bc68f3e71091d87a4caf))
* **deps:** update actions/create-github-app-token digest to bcd2ba4 ([dfa7aa1](https://github.com/dallay/agentsync/commit/dfa7aa1ce1493fc1c97d3f650c4aa36538de17cb))
* **deps:** update codecov/codecov-action digest to e79a696 ([304cae4](https://github.com/dallay/agentsync/commit/304cae479e37e6035b88dc6f51a7c21129a4923c))
* **deps:** update codecov/codecov-action digest to e79a696 ([a9669bb](https://github.com/dallay/agentsync/commit/a9669bbd0dab92862c10daa94abd2bb5c6e7793e))
* **deps:** update dependency @fontsource/geist-mono to v5.2.8 ([04cf39f](https://github.com/dallay/agentsync/commit/04cf39f34bb4647fd5525aeca9e383dad48d75ad))
* **deps:** update dependency @fontsource/geist-mono to v5.2.8 ([2f9ac4b](https://github.com/dallay/agentsync/commit/2f9ac4b10a966ace8f9eed784c22c8a69d23e890))
* **deps:** update dependency @iconify/json to v2.2.479 ([a0f1e7d](https://github.com/dallay/agentsync/commit/a0f1e7d9c4688833866e0bdaef67b10927d54e7f))
* **deps:** update dependency @iconify/json to v2.2.479 ([701fe43](https://github.com/dallay/agentsync/commit/701fe431d585d89d20721f68944a7b9cbcb1edd2))
* **deps:** update github actions ([ff04573](https://github.com/dallay/agentsync/commit/ff04573b202ddd08666b8a0295a83c08f05c6b1b))
* **deps:** update github actions ([071be3a](https://github.com/dallay/agentsync/commit/071be3afa9cc096e21f0d8f2fbc68b42a7b7e9f8))

## [1.46.2](https://github.com/dallay/agentsync/compare/v1.46.1...v1.46.2) (2026-05-24)


### Performance

* allocation-free path glob matching ([06305a8](https://github.com/dallay/agentsync/commit/06305a80497b72b73a35330a4507b17df6bd7541))
* allocation-free path glob matching and lazy string processing ([89ce192](https://github.com/dallay/agentsync/commit/89ce192afbbc9e9671bdbec5346ee96add11696b))


### Chores

* **deps:** update dependency pnpm to v11 ([e961e6a](https://github.com/dallay/agentsync/commit/e961e6a4bd3e0a1fa1f41bfc1bcb67208c574e80))
* **deps:** update dependency pnpm to v11 ([92967df](https://github.com/dallay/agentsync/commit/92967df457017f9e21d64213b394b8188728fe7a))

## [1.46.1](https://github.com/dallay/agentsync/compare/v1.46.0...v1.46.1) (2026-05-23)


### Documentation

* fix technology marker inaccuracies and update agent matrix ([33dcb7d](https://github.com/dallay/agentsync/commit/33dcb7dd9f9b292a7f70939cbf5a7cf4e2cac8e7))
* fix technology marker inaccuracies and update agent matrix ([195f13a](https://github.com/dallay/agentsync/commit/195f13ac1e2ee1e2448aeea5b214e6014f0e45c9))


### Continuous Integration

* allow cargo cache to fail on Windows runners ([83f986d](https://github.com/dallay/agentsync/commit/83f986dbd46a911b031e8dd779aa43eaa0b800a4))
* allow cargo cache to fail on Windows runners ([a6d6a10](https://github.com/dallay/agentsync/commit/a6d6a109c84dfb64a5db70f7103462560c9aefaa))
* standardize workflows using common-actions v2.0.0 ([fb9b98c](https://github.com/dallay/agentsync/commit/fb9b98c18a81a47fafc89214bacb69ed453aa20c))
* standardize workflows using common-actions v2.0.0 ([36d58a8](https://github.com/dallay/agentsync/commit/36d58a8bd73bd1ec90f20f2d36a962ed25cf2d8a))


### Chores

* Delete spec.patch ([3b443c8](https://github.com/dallay/agentsync/commit/3b443c805d2d0266cb7f204ae7b3a4b679814668))
* **deps:** bump devalue from 5.7.1 to 5.8.1 in the npm_and_yarn group across 1 directory ([02b93f9](https://github.com/dallay/agentsync/commit/02b93f9859f183795d71a43a3042622035df986f))
* **deps:** bump devalue in the npm_and_yarn group across 1 directory ([fc62a2c](https://github.com/dallay/agentsync/commit/fc62a2c319816e9e97e27cfe5ef9a584e53edb1e))
* **deps:** update devdependencies ([96d945d](https://github.com/dallay/agentsync/commit/96d945dccea66a5448b41b77ce8eee2ea6b270b5))
* **deps:** update devdependencies ([c88f49e](https://github.com/dallay/agentsync/commit/c88f49e1bba7327841202fbf5bda559a0e7def5a))

## [1.46.0](https://github.com/dallay/agentsync/compare/v1.45.2...v1.46.0) (2026-05-22)


### Features

* **ci:** add npm provenance to release workflow ([c82cf2c](https://github.com/dallay/agentsync/commit/c82cf2ceecff026531f253b2c84934d2666b56d4))
* **ci:** add npm provenance to release workflow ([f66ddc1](https://github.com/dallay/agentsync/commit/f66ddc121f4534d3968f1f8473637ff1860ad4f5))


### Bug Fixes

* cache file read failures to avoid redundant filesystem access ([a4f4299](https://github.com/dallay/agentsync/commit/a4f4299a352c89a1acf4ec2fa88bd5ad166b1f3c))
* **security:** address CodeRabbit review comments ([1b1a637](https://github.com/dallay/agentsync/commit/1b1a63796f8997b88f44e4436b71ce7c811395ec))
* **security:** address CodeRabbit review comments ([58c7f12](https://github.com/dallay/agentsync/commit/58c7f12dbe844843c121af244d52bc5e5c65502d))
* **security:** harden path traversal validation and validate sources ([22dbafd](https://github.com/dallay/agentsync/commit/22dbafd110ecee640c277694e613d6d1711a4ba2))
* **security:** harden path traversal validation and validate sources ([60811c7](https://github.com/dallay/agentsync/commit/60811c73ff72b999b9265e76a66b2abb7616825a))
* **security:** prevent path traversal in NestedGlob search root ([4ab7550](https://github.com/dallay/agentsync/commit/4ab75508f1353d831cb86b75c7c89da2088ac5c3))
* **test:** escape backslashes in absolute path TOML string for Windows compatibility ([b20a90f](https://github.com/dallay/agentsync/commit/b20a90f69501a437f96ee330c129ae31094c780a))


### Performance

* optimize file extension discovery in technology detection ([623a3e8](https://github.com/dallay/agentsync/commit/623a3e85f2daaab49f56c05e2ade70817fc87c7e))
* optimize technology detection with in-memory content caching ([7cd33fe](https://github.com/dallay/agentsync/commit/7cd33fe6df903b21750222e4ccca06c2e97b31b4))
* optimized technology detection with in-memory content caching ([111e0a7](https://github.com/dallay/agentsync/commit/111e0a78d6b5d5e9d16c99e381a5d9950fefd273))
* unify nested project discovery and metadata collection in technology detection ([b2248eb](https://github.com/dallay/agentsync/commit/b2248ebcf3b56b1e24f2f3e6480296593f811929))


### Documentation

* fix CLI reference drift and missing flags ([dafd051](https://github.com/dallay/agentsync/commit/dafd051d368cb2ba4c111b41191dba49339e5dde))
* update combo evaluation status from deferred to active ([5f8aed5](https://github.com/dallay/agentsync/commit/5f8aed5fe44281af4c6bcde17219ffb76caa59eb))
* Update combo evaluation status from deferred to active ([eee9b07](https://github.com/dallay/agentsync/commit/eee9b0709d7fc8258674221c98769149d0ad4e94))


### Tests

* add unit tests for path validation and detect coverage ([0b28ba9](https://github.com/dallay/agentsync/commit/0b28ba9d4fa2de04a9a0c29c1eab1cbb19200f89))


### Chores

* **deps:** lock file maintenance ([0492434](https://github.com/dallay/agentsync/commit/04924344b1db6a388ef7b17a4da98cc371aecdc1))
* **deps:** update dependency @dallay/agentsync to v1.45.2 ([d11678a](https://github.com/dallay/agentsync/commit/d11678af10c6340f0a29951ef19e815fbb3a40a6))
* **deps:** update dependency @dallay/agentsync to v1.45.2 ([73c95d2](https://github.com/dallay/agentsync/commit/73c95d286275a4b00a12373381dcb1f926025b60))
* Use revalidate_unlink_path for symlink removal ([de50e8d](https://github.com/dallay/agentsync/commit/de50e8d259d98eee4de2b3d44eb29175c218a1c8))

## [1.45.2](https://github.com/dallay/agentsync/compare/v1.45.1...v1.45.2) (2026-05-11)


### Bug Fixes

* **ci:** run required checks in merge queue ([e307f4b](https://github.com/dallay/agentsync/commit/e307f4b2aef3d70cdfa4ab80f50dca06ff3a88c7))
* remove legacy OPENCODE.md support ([a4896a2](https://github.com/dallay/agentsync/commit/a4896a2037fc3d95d80d0f8ba5e7cc7a3717dc8b))
* use AGENTS.md for OpenCode instructions ([d2352e6](https://github.com/dallay/agentsync/commit/d2352e63972772dc24fef73fe8560373033affc4))
* use AGENTS.md for OpenCode instructions ([de4271c](https://github.com/dallay/agentsync/commit/de4271c845ef920efcd6b12b9faa9653c5cda4ff))


### Documentation

* clarify OPENCODE.md (legacy) in wizard scan lists ([25a6ba8](https://github.com/dallay/agentsync/commit/25a6ba8aea78d64c84b93ae53679895cc7b171aa))


### Chores

* **deps:** update pnpm/action-setup action to v6.0.6 ([261d90f](https://github.com/dallay/agentsync/commit/261d90ffd0e44617142c38b362e6003f7066a175))
* **deps:** update pnpm/action-setup action to v6.0.6 ([da0b383](https://github.com/dallay/agentsync/commit/da0b3838688d610d1ac8a11a9f3c7bafb6018d27))
* rules ([f65a496](https://github.com/dallay/agentsync/commit/f65a49616e75a8cad384e4fc17d21ed68d7259f4))

## [1.45.1](https://github.com/dallay/agentsync/compare/v1.45.0...v1.45.1) (2026-05-08)


### Bug Fixes

* collapse nested if in detect.rs for clippy ([6017dac](https://github.com/dallay/agentsync/commit/6017dac5e2d3dc61f3da9d800c3a9e34785c31ad))
* detect technologies in multi-project repositories (issue [#409](https://github.com/dallay/agentsync/issues/409)) ([6b2798f](https://github.com/dallay/agentsync/commit/6b2798fab4c656cc4b709011a83551e1a08d50cc))
* detect technologies in nested projects (issue [#409](https://github.com/dallay/agentsync/issues/409)) ([b7b0969](https://github.com/dallay/agentsync/commit/b7b0969186303003befdc2057a736bcebaad578a))


### Performance

* address tech detection PR review feedback ([46b399b](https://github.com/dallay/agentsync/commit/46b399bc2306174d07ad4df747f2c716facf6408))
* optimize technology detection and workspace resolution ([7e4e7da](https://github.com/dallay/agentsync/commit/7e4e7daa5b4e1a25ccc3cb2c35a4119acc19f0c5))
* optimize technology detection and workspace resolution ([b99377d](https://github.com/dallay/agentsync/commit/b99377d298cfdfe9f53920b3502c36ca2cd76717))


### Styles

* fix cargo fmt issues ([a68144f](https://github.com/dallay/agentsync/commit/a68144fba8d40368671763efb8e1758c83565e3e))


### Code Refactoring

* fix path adjustment and add optimizations for nested project discovery ([b3a9a67](https://github.com/dallay/agentsync/commit/b3a9a671937a3667c6c285d69ce4557194e075ac))


### Tests

* add unit tests for nested project discovery ([01469c4](https://github.com/dallay/agentsync/commit/01469c4400fe2d2ec40a8a71b8a1128c4cbb3d45))

## [1.45.0](https://github.com/dallay/agentsync/compare/v1.44.0...v1.45.0) (2026-05-02)


### Features

* add .dockerignore and enhance skill installation paths ([bf00f99](https://github.com/dallay/agentsync/commit/bf00f99631ee9509ba7e236832f81e472d6589ff))


### Bug Fixes

* address review feedback for skill output ([04ed0ff](https://github.com/dallay/agentsync/commit/04ed0ffa96037e52eba4d8eda051ccafffa55cc3))
* optimize compression cache to use Rc&lt;str&gt; for reduced memory allocation ([44633a3](https://github.com/dallay/agentsync/commit/44633a3f25a449736e58d225bb28168fc9496883))
* prevent circular symlinks in symlink-contents sync type ([634da57](https://github.com/dallay/agentsync/commit/634da57127c64b8e58d303f3df3b6c45cc690f78))
* update Astro and uuid dependencies to latest versions ([fcd392c](https://github.com/dallay/agentsync/commit/fcd392c87522f7a50fd51724ab409d05f801683f))
* update common-actions references from [@v2](https://github.com/v2) to [@v2](https://github.com/v2).0.0 ([4c14daa](https://github.com/dallay/agentsync/commit/4c14daa8cc50fc79f5e85f94ec461782c1881cff))


### Documentation

* fix skill command description to match CLI help text ([1b74252](https://github.com/dallay/agentsync/commit/1b742527fb1ba51aee3185a013e80227694da01d))


### Tests

* add diffutils to Arch E2E container for suggest scenario ([f2be824](https://github.com/dallay/agentsync/commit/f2be824815a091b8ce90ed12064263b3b5e7be70))
* align skill installed fixtures with filesystem state ([738f232](https://github.com/dallay/agentsync/commit/738f232bc827a4e0083edc7b262139647ac8083a))

## [1.44.0](https://github.com/dallay/agentsync/compare/v1.43.0...v1.44.0) (2026-05-02)


### Features

* add experimental init TUI mode ([4e26099](https://github.com/dallay/agentsync/commit/4e260995ff76f07ef1093d2b856e8f07ad693521))
* improve apply and clean output ([f6a65c9](https://github.com/dallay/agentsync/commit/f6a65c917091957a0337e0cb528a5d8649839495))
* improve skill command output ([ded88ed](https://github.com/dallay/agentsync/commit/ded88ed85a0947f91e0791d5e47a14d01a44fb9c))
* improve status output readability ([6d9233c](https://github.com/dallay/agentsync/commit/6d9233ce871ca571e9e1ba34fd9ce965f87695e9))
* introduce shared human output formatter ([dcaf855](https://github.com/dallay/agentsync/commit/dcaf8554fb4f3a02d2ed0ae04a6f921724b945b4))


### Bug Fixes

* address TUI and summary review feedback ([ad03e7d](https://github.com/dallay/agentsync/commit/ad03e7d4a7a927ab382291b8bfa6bd3d532d7cb6))
* **docs:** update vulnerable Astro dependencies ([3c125f7](https://github.com/dallay/agentsync/commit/3c125f76bbf07ea39cbf66c27910d5339bd734cd))
* include omitted summary counts ([6192669](https://github.com/dallay/agentsync/commit/61926690f8b0ec3f86f2e71faa9166c9224be4c8))
* restore guided install E2E output ([f96ec2e](https://github.com/dallay/agentsync/commit/f96ec2e7d3ba7ed453b4fe787e7fdf1e74dc936c))
* skip existing suggested skills ([765e2d8](https://github.com/dallay/agentsync/commit/765e2d8197561debde870ef4c4c92764e5bcec48))


### Documentation

* add CLI TUI compatibility contract ([c28d694](https://github.com/dallay/agentsync/commit/c28d694984a248dd680bc276de9b83802ccce627))
* update technology and skill counts for accuracy ([1181911](https://github.com/dallay/agentsync/commit/1181911052125d971d6f459e3cc5c2fde53ca729))


### Code Refactoring

* prepare init wizard renderer seam ([a2aad15](https://github.com/dallay/agentsync/commit/a2aad15acb7c45905bae8a3d4dfb64edcbdf2567))


### Continuous Integration

* remove contributor workflow ([e15eac6](https://github.com/dallay/agentsync/commit/e15eac63ff74a2527e609c6f2574b95d41d1518e))


### Tests

* align module map clean output expectation ([cbe3bde](https://github.com/dallay/agentsync/commit/cbe3bded34d4e8e442ef0deed5af7a484553b379))
* align skill suggest output expectations ([f7a7617](https://github.com/dallay/agentsync/commit/f7a7617eb5ba6b480e68957b961002a2fb629d42))
* cover status output render branches ([8d9909e](https://github.com/dallay/agentsync/commit/8d9909ee6cd91c8252e43df15df3ddf0d3d29f67))

## [1.43.0](https://github.com/dallay/agentsync/compare/v1.42.10...v1.43.0) (2026-05-01)


### Features

* **skills:** add React/frontend parity with autoskills ([6050d89](https://github.com/dallay/agentsync/commit/6050d89fa8c78096bdec90c01d50196fa493b0a8))
* **skills:** add React/frontend parity with autoskills ([211297f](https://github.com/dallay/agentsync/commit/211297f7c9329219ea07bf1ff7a7ec73c9e0f112))
* **skills:** expand suggestion catalog coverage ([bd2ea4d](https://github.com/dallay/agentsync/commit/bd2ea4df26aa1a30bdbf54ba8f55f21f64a09b84))
* **skills:** expand suggestion catalog coverage ([48dcca9](https://github.com/dallay/agentsync/commit/48dcca905a32c297a88f6aece4ea2bb8295df62a))
* **suggest:** add JS frontend autoskills parity ([ebc8deb](https://github.com/dallay/agentsync/commit/ebc8deb12aff654a4794920ed48619b69393b427))
* **suggest:** add JS frontend autoskills parity ([0c5a2e2](https://github.com/dallay/agentsync/commit/0c5a2e282663da37114bdb645058e1d399c2a5b6))
* **suggest:** add Python dependency detection ([69431c5](https://github.com/dallay/agentsync/commit/69431c5b5bf42061ccbbf8dbbf0f3386cca132e5))
* **suggest:** add Python dependency detection ([444428e](https://github.com/dallay/agentsync/commit/444428ec751a268802e8d14d45def5e83b33e9ab))


### Bug Fixes

* apply CodeRabbit auto-fixes ([84318f9](https://github.com/dallay/agentsync/commit/84318f9c225ab86d2415abadf814b436bb089937))
* **e2e:** update install-all Python expectations ([578c47f](https://github.com/dallay/agentsync/commit/578c47f60bc674e9dea8f32dab56f94287ab4701))
* harden tar archive path validation ([bf1d505](https://github.com/dallay/agentsync/commit/bf1d5055f7ec32e61916bfdedfdd026a7eabcfd9))
* remove catalog dependency from root to fix CI release workflow ([d7c1836](https://github.com/dallay/agentsync/commit/d7c18360f3faa7db59c4314ace25e799adc10675))
* resolve merge conflicts with origin/main (Python suggest parity) ([10a9de4](https://github.com/dallay/agentsync/commit/10a9de4d7904a40062471758102c1d503afb050e))
* **security:** harden archive extraction against cross-platform path traversal ([226bfa3](https://github.com/dallay/agentsync/commit/226bfa37c99214696349fe0d9327a808132a740c))
* **security:** harden archive extraction against path traversal ([9008c31](https://github.com/dallay/agentsync/commit/9008c31ce77ff115d1b8a7f713f9b37f620e84b4))
* **suggest:** address Python detection review feedback ([346dc09](https://github.com/dallay/agentsync/commit/346dc09c3965312c25700a27de1e4cbe7462d272))
* **suggest:** use local skill sources in E2E ([1e2dc03](https://github.com/dallay/agentsync/commit/1e2dc03c6344209c1bad21a70cf4777bba5326ef))
* update rustls-webpki to patched version ([15721c3](https://github.com/dallay/agentsync/commit/15721c3f3444dc56d5dac691e7367a9400f15717))


### Performance

* optimize technology detection via single-pass metadata collection ([0cd4158](https://github.com/dallay/agentsync/commit/0cd4158f3910c648eb6e16d01d913932fe6a7ff3))
* optimize technology detection via single-pass metadata collection ([c101dcc](https://github.com/dallay/agentsync/commit/c101dcc0a0860731985177f1b5703c6ace0a0fcc))


### Documentation

* update CLI reference for accuracy and supported technologies ([1de4592](https://github.com/dallay/agentsync/commit/1de4592ab6c0b30344bcd29d4e667a10e1c7dd07))


### Tests

* fix tar path generation for Windows test runners ([e1e31bd](https://github.com/dallay/agentsync/commit/e1e31bdd38e44a725861f9e8ab59233c9f43a5de))


### Chores

* **deps:** bump all rate-limited and major dependencies ([ccd3d9a](https://github.com/dallay/agentsync/commit/ccd3d9a83af08a4c6ba2cab246a14e26d500ff12))
* **deps:** lock file maintenance ([f89605c](https://github.com/dallay/agentsync/commit/f89605cbf9e5d41b50c9ab541f339ec7d4091aff))
* **deps:** lock file maintenance ([5cef41c](https://github.com/dallay/agentsync/commit/5cef41cd9294221cc19e3e74927d7470d81bbe24))
* **deps:** update actions/create-github-app-token digest to 1b10c78 ([4fa1018](https://github.com/dallay/agentsync/commit/4fa10184c91c2214b1e21b391a4b8aab2232b94e))
* **deps:** update all rate-limited and major dependency upgrades ([c20480d](https://github.com/dallay/agentsync/commit/c20480d9ea0825edeb543fa7cb23ed5b47bc8714))
* **deps:** update cargo dependencies ([4d61ca3](https://github.com/dallay/agentsync/commit/4d61ca3f6d15ef9dfa86143f1c002bab4c9f908d))
* **deps:** update dependency astro to v6.1.6 [security] ([e014410](https://github.com/dallay/agentsync/commit/e0144108e89ba84e3252a40d53a5529f35dafd33))
* **deps:** update dependency astro to v6.1.6 [security] ([02cdda5](https://github.com/dallay/agentsync/commit/02cdda58745a80fcae4a1f090ed10dbbe538ead8))
* **deps:** update github actions ([674b6d0](https://github.com/dallay/agentsync/commit/674b6d01397e9e45d82a524d920a0d2844e1619a))
* **deps:** update github actions ([63be8c5](https://github.com/dallay/agentsync/commit/63be8c55df4165defa47463f176cc3dadb60367a))
* **deps:** update node.js to v24.15.0 ([8975f8c](https://github.com/dallay/agentsync/commit/8975f8c7c17cd40226c4d8ffa92c6204bdfbe7fd))
* update opencode plugin dependencies ([ccaaee5](https://github.com/dallay/agentsync/commit/ccaaee581e6f9746fa0ad8bfad79faf864cbd28e))

## [1.42.10](https://github.com/dallay/agentsync/compare/v1.42.9...v1.42.10) (2026-04-17)


### Bug Fixes

* improve CI and E2E network resilience for apt-get ([f3f6a5b](https://github.com/dallay/agentsync/commit/f3f6a5bdb0c84039dbe510e5dfb1b7b9df068ca1))
* robust apt-get retries in CI and E2E ([9052789](https://github.com/dallay/agentsync/commit/90527898cc0e44732fce9475e47370d4cc5fccee))


### Chores

* Convert skill docs to pointer files ([5472851](https://github.com/dallay/agentsync/commit/54728514f8e36998d84f11b503201c30da7e12cf))
* **deps:** update devdependencies ([#358](https://github.com/dallay/agentsync/issues/358)) ([5511f1e](https://github.com/dallay/agentsync/commit/5511f1e5ebaaa3d04a60595a3d4e738c2567dc98))

## [1.42.9](https://github.com/dallay/agentsync/compare/v1.42.8...v1.42.9) (2026-04-16)


### Bug Fixes

* **deps:** allow build scripts for esbuild, lefthook, and sharp ([c153178](https://github.com/dallay/agentsync/commit/c153178e424da573c9d1e4fd6b751be927e00083))


### Performance

* optimize hot paths in symlink and path handling ([#354](https://github.com/dallay/agentsync/issues/354)) ([2715b89](https://github.com/dallay/agentsync/commit/2715b8956b1849b629b39cf1067dc6a31971e5d4))


### Documentation

* add crates.io and npm badges to READMEs ([119ca74](https://github.com/dallay/agentsync/commit/119ca747ca19ac6c13509c95834ea40abc5e985d))


### Chores

* **deps:** update devdependencies ([#353](https://github.com/dallay/agentsync/issues/353)) ([54f0408](https://github.com/dallay/agentsync/commit/54f0408ca09c95f95e029356e1b14d2dd08e7bc5))

## [1.42.8](https://github.com/dallay/agentsync/compare/v1.42.7...v1.42.8) (2026-04-15)


### Bug Fixes

* apply CodeRabbit auto-fixes ([233615a](https://github.com/dallay/agentsync/commit/233615a64e1b663c0d6e8706dc941064f5f2dec1))
* **security:** prevent information disclosure via symlinks in skill installation ([aa860ab](https://github.com/dallay/agentsync/commit/aa860ab8599df8030d1e422cebdb0ff365cbf209))
* **security:** prevent information disclosure via symlinks in skill installation ([365b644](https://github.com/dallay/agentsync/commit/365b644cd2e67cb2dc70294288a2a9744f8d974f))

## [1.42.7](https://github.com/dallay/agentsync/compare/v1.42.6...v1.42.7) (2026-04-14)


### Bug Fixes

* restore changelog chronological order, hoist invalidate_discovery_caches, clarify docs ([2afe5e2](https://github.com/dallay/agentsync/commit/2afe5e2ffcd6eb2335965efe3d3d4291c8d896de))


### Styles

* Combine expect call into single line ([9c640bd](https://github.com/dallay/agentsync/commit/9c640bd5943189ee216f81c174ae4e4c492c66ab))

## [1.38.0](https://github.com/dallay/agentsync/compare/v1.37.0...v1.38.0) (2026-04-03)


### Features

* add dallay/agents-skills deterministic resolution and catalog entries ([#296](https://github.com/dallay/agentsync/issues/296)) ([cdcd4ab](https://github.com/dallay/agentsync/commit/cdcd4ab378e01f4a3efb6ac2fb40f2d002418da2))


### Performance

* implement caching for NestedGlob and project root ([#293](https://github.com/dallay/agentsync/issues/293)) ([039a868](https://github.com/dallay/agentsync/commit/039a86827fb20c07b907a9ace47e2a62c25a3f7c))


### Documentation

* add managed agent config layout section to wizard-generated AGENTS.md ([705836b](https://github.com/dallay/agentsync/commit/705836b58c6ddd5d8245d0b35ba2951e4b2f8cc7))
* improve formatting and clarity in proposal, spec, and tasks documentation ([93d5eb3](https://github.com/dallay/agentsync/commit/93d5eb3883c1bebd75289f362ec2f3b469f064e2))
* mark TASK-07 as complete in tasks.md ([cca30e6](https://github.com/dallay/agentsync/commit/cca30e6c82adee247c3e198f005c7dc25d633c09))


### Chores

* **deps:** bump the npm_and_yarn group across 2 directories with 1 update ([#289](https://github.com/dallay/agentsync/issues/289)) ([0d72b77](https://github.com/dallay/agentsync/commit/0d72b77028142d2ffe8c9178716c3a9bd72cf7b8))
* **deps:** lock file maintenance ([#292](https://github.com/dallay/agentsync/issues/292)) ([244590a](https://github.com/dallay/agentsync/commit/244590a425b437ea597f7a9af8920deeb69e3aa9))
* **deps:** update dependency @dallay/agentsync to v1.37.0 ([#291](https://github.com/dallay/agentsync/issues/291)) ([b4e2fb8](https://github.com/dallay/agentsync/commit/b4e2fb846d19d973f3b423d25c46c3cb6a4e6afa))
* **deps:** update dependency @iconify/json to v2.2.458 ([#294](https://github.com/dallay/agentsync/issues/294)) ([0cc22fe](https://github.com/dallay/agentsync/commit/0cc22fe236db2ee9de30e7543d8da8152c70d3b0))
* **deps:** update docker/login-action action to v4.1.0 ([#295](https://github.com/dallay/agentsync/issues/295)) ([4fb81a5](https://github.com/dallay/agentsync/commit/4fb81a58ee3412fc85d045b5b662cca25017ca79))
* **deps:** update rust crate zip to v8.5.0 ([#285](https://github.com/dallay/agentsync/issues/285)) ([56b5cef](https://github.com/dallay/agentsync/commit/56b5cef976b16aab53b55ea16cc0183f93b10274))
* **deps:** update cargo dependencies ([#340](https://github.com/dallay/agentsync/issues/340)) ([c20cb94](https://github.com/dallay/agentsync/commit/c20cb9438a39fd4bd0f95607607c04580a949f6d))
* **deps:** update dependency @dallay/agentsync to v1.42.3 ([#338](https://github.com/dallay/agentsync/issues/338)) ([1ad6751](https://github.com/dallay/agentsync/commit/1ad6751d0a60da608641476fbb671505b758e68a))
* **deps:** update dependency @iconify/json to v2.2.460 ([#337](https://github.com/dallay/agentsync/issues/337)) ([89071c0](https://github.com/dallay/agentsync/commit/89071c02de5251ec788612855a4ffcb242d1d39a))
* **deps:** update major upgrades ([#347](https://github.com/dallay/agentsync/issues/347)) ([d2e5c90](https://github.com/dallay/agentsync/commit/d2e5c90fb09805d9258ec4d68986c3d83302eaed))

## [1.42.5](https://github.com/dallay/agentsync/compare/v1.42.4...v1.42.5) (2026-04-13)


### Bug Fixes

* **status:** align symlink-contents status semantics ([#344](https://github.com/dallay/agentsync/issues/344)) ([6008b93](https://github.com/dallay/agentsync/commit/6008b93cff6ef9e2d94acb4f23ec050a4e4cd055))


### Performance

* optimize path glob matching and reduce allocations ([#333](https://github.com/dallay/agentsync/issues/333)) ([fc5545d](https://github.com/dallay/agentsync/commit/fc5545d54bd4eeb58d743721a284c1ccae76c178))


### Chores

* 🛠 add package-lock.json for dependency management ([d6452bc](https://github.com/dallay/agentsync/commit/d6452bcf3664e767f192c09ad96f31b871e3c0c1))
* **deps:** update devdependencies ([#336](https://github.com/dallay/agentsync/issues/336)) ([a04a17a](https://github.com/dallay/agentsync/commit/a04a17ae55ea41d010b8749c39d97f0b0976aa42))

## [1.42.4](https://github.com/dallay/agentsync/compare/v1.42.3...v1.42.4) (2026-04-09)


### Bug Fixes

* **security:** restrict permissions on generated MCP configs ([#331](https://github.com/dallay/agentsync/issues/331)) ([8b0ff43](https://github.com/dallay/agentsync/commit/8b0ff43b4d0bd2d30dc203d437816f7f3958c4ee))

## [1.42.3](https://github.com/dallay/agentsync/compare/v1.42.2...v1.42.3) (2026-04-06)


### Bug Fixes

* **install:** cleanup download.tmp after extracting remote skill archives ([7344cc4](https://github.com/dallay/agentsync/commit/7344cc4c2e83b4d0edea0595d7312399c3f33600))
* **install:** cleanup download.tmp after extracting remote skill archives ([#330](https://github.com/dallay/agentsync/issues/330)) ([d9ddad8](https://github.com/dallay/agentsync/commit/d9ddad8d018b6db1777167c5311d62b19039b86c))


### Documentation

* improve formatting and clarity in documentation files ([90c6d9b](https://github.com/dallay/agentsync/commit/90c6d9b1a678cdb9d429e92264bb12ff556d0215))

## [1.42.2](https://github.com/dallay/agentsync/compare/v1.42.1...v1.42.2) (2026-04-06)


### Bug Fixes

* resolve PR review issues ([#327](https://github.com/dallay/agentsync/issues/327)) ([ecad40f](https://github.com/dallay/agentsync/commit/ecad40f9cf3fbfe415ad39c51cd3d1ab330d281f))


### Performance

* optimize linker path processing and validation ([#318](https://github.com/dallay/agentsync/issues/318)) ([d114693](https://github.com/dallay/agentsync/commit/d114693967e4a17beef38688a386d14b5c281cf5))

## [1.42.1](https://github.com/dallay/agentsync/compare/v1.42.0...v1.42.1) (2026-04-06)


### Bug Fixes

* harden catalog skill installation validation ([9ebd5ac](https://github.com/dallay/agentsync/commit/9ebd5ac1148d4331da81a40b61cfcd5f08918b74))
* tighten catalog install source resolution ([97f5f71](https://github.com/dallay/agentsync/commit/97f5f71ea69836977827905dc316b04e8a447032))


### Tests

* update catalog combo expectations ([be6932d](https://github.com/dallay/agentsync/commit/be6932d19c9fe37d84fe6d22aa44ae540b1ef3ba))


### Chores

* **deps:** lock file maintenance ([#321](https://github.com/dallay/agentsync/issues/321)) ([f10842d](https://github.com/dallay/agentsync/commit/f10842dfbbec27c80ee8464a19c1019dc0a6789d))

## [1.42.0](https://github.com/dallay/agentsync/compare/v1.41.0...v1.42.0) (2026-04-05)


### Features

* add '@biomejs/*' to minimumReleaseAgeExclude in pnpm workspace configuration ([76d7da1](https://github.com/dallay/agentsync/commit/76d7da1cb5f49868b4f8159f463515a6e61d4b65))
* add `nested-glob` target type for monorepo/multi-module AGENTS.md discovery ([#234](https://github.com/dallay/agentsync/issues/234)) ([4ea1d59](https://github.com/dallay/agentsync/commit/4ea1d59f7fec6dbf237e1f6dd5abdf3715d5326e))
* add AgentSync configuration, AI agent symlink management, and Rust skill docs ([9c7cd87](https://github.com/dallay/agentsync/commit/9c7cd87d8f3116ae4180922ae5161b37dd070d2a))
* add agentsync doctor command for advanced diagnostics ([#137](https://github.com/dallay/agentsync/issues/137)) ([cc9f040](https://github.com/dallay/agentsync/commit/cc9f040eb57350b6af4ee9549f1f82ddc29ff511))
* add ASCII banner to CLI output ([#129](https://github.com/dallay/agentsync/issues/129)) ([b58b28f](https://github.com/dallay/agentsync/commit/b58b28fc4ec42f63ce44bc45b03ac4277fe90e50))
* add background version check with local cache ([d6b66e6](https://github.com/dallay/agentsync/commit/d6b66e635a142abb98fc7c32aaac13df5ee88463)), closes [#242](https://github.com/dallay/agentsync/issues/242)
* add Cursor MCP support ([#90](https://github.com/dallay/agentsync/issues/90)) ([c49235e](https://github.com/dallay/agentsync/commit/c49235e08a1c7a215847551090226236758abdff))
* add dallay/agents-skills deterministic resolution and catalog entries ([#296](https://github.com/dallay/agentsync/issues/296)) ([cdcd4ab](https://github.com/dallay/agentsync/commit/cdcd4ab378e01f4a3efb6ac2fb40f2d002418da2))
* add Docker support and publish workflow to release pipeline ([40f16a2](https://github.com/dallay/agentsync/commit/40f16a25c6a91918ba3aba29eaa2ecc72711eba8))
* add Docker support and publish workflow to release pipeline ([62c8ac0](https://github.com/dallay/agentsync/commit/62c8ac02a725521b250909f910f652dd6b9ffdc1))
* add GitHub Actions for label management and synchronization ([77e0e08](https://github.com/dallay/agentsync/commit/77e0e08e8708542f9b925266be635c113c84870b))
* add GitHub URL conversion for ZIP downloads and implement condition-based waiting skill ([#160](https://github.com/dallay/agentsync/issues/160)) ([86be61b](https://github.com/dallay/agentsync/commit/86be61b94fa83f3d9fc106fb6e6e4714a44fbb47))
* add interactive configuration wizard and default agents support ([#133](https://github.com/dallay/agentsync/issues/133)) ([2f3d290](https://github.com/dallay/agentsync/commit/2f3d290343db2cbfc5ee1dcf97ce092c6d48a960))
* Add interactive wizard for migrating existing agent configurations ([#117](https://github.com/dallay/agentsync/issues/117)) ([fa33554](https://github.com/dallay/agentsync/commit/fa3355434e93e72a8a418b1bef1839acf7447309))
* add MCP (Model Context Protocol) config generation for Claude, Copilot, Gemini, VS Code, and OpenCode ([82ddf0a](https://github.com/dallay/agentsync/commit/82ddf0ac53c76f95a7e71c38f59c2e213d001b78))
* add MCP (Model Context Protocol) config generation for Claude, Copilot, Gemini, VS Code, and OpenCode ([f555e95](https://github.com/dallay/agentsync/commit/f555e95f7afcf282af31f6f5554ab42d35e4fbb0))
* add NPM wrapper for npx distribution ([0658101](https://github.com/dallay/agentsync/commit/0658101f7cf48fca2229caf849ecec3812b94ba2))
* add npx wrapper for agentsync and publish platform-specific NPM packages ([28a56a2](https://github.com/dallay/agentsync/commit/28a56a214cd806e186702fd1df7df711588a6c97))
* add npx wrapper for agentsync and publish platform-specific NPM packages ([3f2ed71](https://github.com/dallay/agentsync/commit/3f2ed71224d8b732a7b7e8df99dac283f5f7e7eb))
* add OpenAI Codex CLI support ([7f3ac8c](https://github.com/dallay/agentsync/commit/7f3ac8ce31a9fdbc739735db2ed0e998907fccfe)), closes [#51](https://github.com/dallay/agentsync/issues/51)
* add repository-based skill suggestions ([#272](https://github.com/dallay/agentsync/issues/272)) ([a534ace](https://github.com/dallay/agentsync/commit/a534ace5b8542cc800489f6a017dce48bd06cd48))
* add status command to cli ([#96](https://github.com/dallay/agentsync/issues/96)) ([8708f8a](https://github.com/dallay/agentsync/commit/8708f8aa58566826d80f50c83b69a435e94b1a37))
* Add support for 34 new AI agents ([#195](https://github.com/dallay/agentsync/issues/195)) ([49a576d](https://github.com/dallay/agentsync/commit/49a576d3fa95dbf42ecad589e5bca8f21b464d93))
* add wizard agent config layout guidance ([fa435fe](https://github.com/dallay/agentsync/commit/fa435feb0e7afe0532a9d1e24faf878768f9f715))
* added documentation website ([cc2d328](https://github.com/dallay/agentsync/commit/cc2d328830c324b22a88dfecd742a32e76da42e3))
* Cache fs::canonicalize results to reduce I/O ([a19fe36](https://github.com/dallay/agentsync/commit/a19fe3685001d8463faf87acaf95d39308057071))
* **ci:** install gcc-12 on ubuntu runners to avoid aws-lc-sys gcc bug ([0847d01](https://github.com/dallay/agentsync/commit/0847d0119b6ccf0d94bd983a978dc18d4d7d14ec))
* **ci:** update checkout action and pnpm install flags in workflows ([6381b76](https://github.com/dallay/agentsync/commit/6381b76be4ea9d068aefab00a443d782b2f937c2))
* **ci:** update deploy-docs workflow to use --no-frozen-lockfile for pnpm install ([dbca1c6](https://github.com/dallay/agentsync/commit/dbca1c62ce56aeb4f98a689f98cd929273cfca26))
* complete release workflow with docker support and security hardening ([e5ef7eb](https://github.com/dallay/agentsync/commit/e5ef7eb0f8e9fa11cef5a0dc7991fbc92a26297d))
* **deps:** release 1.x.x ([d03622c](https://github.com/dallay/agentsync/commit/d03622c42ff31c3d603ea1de964c467a15750366))
* detect and migrate existing agent skills, commands, and configs during init wizard ([#259](https://github.com/dallay/agentsync/issues/259)) ([a3a9802](https://github.com/dallay/agentsync/commit/a3a980232901e70cc267dd4b72fc10b81df3c229))
* **docs:** improve CLI and configuration documentation ([599a39d](https://github.com/dallay/agentsync/commit/599a39d039561b269ad8b830c1e902906801c07d))
* **docs:** improve CLI and configuration documentation ([2b9f349](https://github.com/dallay/agentsync/commit/2b9f349a55b5b4582c400d198a8df0a369ef5391))
* enhance issue labeler with word-boundary regex matching ([1341a0d](https://github.com/dallay/agentsync/commit/1341a0df9a7939aeb5a2d3a90cfa970feb829907))
* Enhance skill installation with provider ID resolution and UX improvements ([#319](https://github.com/dallay/agentsync/issues/319)) ([21533c2](https://github.com/dallay/agentsync/commit/21533c26955acc5f6c62968d81b529781ab83efd))
* enhance variable substitution with logging and robust tests ([30b1025](https://github.com/dallay/agentsync/commit/30b102521c4aa7c7dc9e2ff8259681bdf7a68b44))
* first release 0.1.0 ([743f490](https://github.com/dallay/agentsync/commit/743f490d2feabfcf418880f16a5737b8f40ac863))
* first release 0.1.0 ([041d51d](https://github.com/dallay/agentsync/commit/041d51d1adcfac2ed9695fddb7e45bd7a072ba03))
* ignore backup files in .gitignore by default ([#179](https://github.com/dallay/agentsync/issues/179)) ([fa2ab34](https://github.com/dallay/agentsync/commit/fa2ab34d154dc87d440c220eda7906a30cbcc55e))
* Implement autoskills discovery and update Windows setup documentation ([#288](https://github.com/dallay/agentsync/issues/288)) ([f6fb8c8](https://github.com/dallay/agentsync/commit/f6fb8c870a4ab4bd9a3b63d140225c002add11a1))
* implement variable substitution (templating) for instruction files ([375aabb](https://github.com/dallay/agentsync/commit/375aabb4d022cc55123eaabad61df8434e72e0b7))
* implement variable substitution (templating) for instruction files ([d370f16](https://github.com/dallay/agentsync/commit/d370f167117513d07f8bc1bdf50d44823e37cb2c))
* **init:** add bundled agentsync skill installation flow ([2db0403](https://github.com/dallay/agentsync/commit/2db0403647ef03c1584501ebab2f65ac6eb18d7b))
* **init:** expand scan_agent_files to detect 32 agents; add tests; cargo test passes ([#203](https://github.com/dallay/agentsync/issues/203)) ([9b29ac6](https://github.com/dallay/agentsync/commit/9b29ac60bddaf1fbdddcda04475e23b52a8e726d))
* initial release of AgentSync ([04fa108](https://github.com/dallay/agentsync/commit/04fa108cd5ad51f75a436186c6a18b7925e8ebf2))
* **mcp:** add Codex MCP support and unify agent alias resolution ([#140](https://github.com/dallay/agentsync/issues/140)) ([0013d71](https://github.com/dallay/agentsync/commit/0013d7116630686d5efa7fe283fa937d2c6f67a1))
* migrate from semantic-release to release-please ([#237](https://github.com/dallay/agentsync/issues/237)) ([f531f01](https://github.com/dallay/agentsync/commit/f531f010b74457cd292e7a6d91650b0acc446385))
* migrate package naming to [@dallay](https://github.com/dallay) scope and update platform dependencies ([0b9d351](https://github.com/dallay/agentsync/commit/0b9d351755664282b8a4cd67da3ddad4868985ae))
* nested agent context ([#242](https://github.com/dallay/agentsync/issues/242)) ([79bc0fa](https://github.com/dallay/agentsync/commit/79bc0fa5660e09dc799c0b86400b82aeb64bfe53))
* Optimize directory iteration and MCP config generation ([#229](https://github.com/dallay/agentsync/issues/229)) ([9a01e2b](https://github.com/dallay/agentsync/commit/9a01e2bab597ce9416b386beaada3a1427247ad7))
* refine GitHub label management and labeling rules ([90d07e6](https://github.com/dallay/agentsync/commit/90d07e6384451d50bdf66b80c77d0579fa5c4609))
* **release:** build x86_64-unknown-linux-gnu natively instead of using cross ([ef1a2e7](https://github.com/dallay/agentsync/commit/ef1a2e7b18650ede524d6f9883e0ed7e72d0f2ef))
* **release:** reset version to 0.1.0 and initialize changelog ([c7391c7](https://github.com/dallay/agentsync/commit/c7391c7ef933dfed646e0e1a21024cbc22acb70b))
* skills sh integration ([#123](https://github.com/dallay/agentsync/issues/123)) ([3a2a7ef](https://github.com/dallay/agentsync/commit/3a2a7efde50ea592f01ec31deca67d4fd82b50b8))
* skills sh integration ([#94](https://github.com/dallay/agentsync/issues/94)) ([051908f](https://github.com/dallay/agentsync/commit/051908f88c6c4aa092b1dce74809df2b391ccae8))
* **skills:** add agentsync guidance and broaden design recommendations ([#314](https://github.com/dallay/agentsync/issues/314)) ([407de7c](https://github.com/dallay/agentsync/commit/407de7c08576c4a935852dfb843d754af6e636da))
* **suggest:** add 37 technology detections across 9 categories ([541b750](https://github.com/dallay/agentsync/commit/541b750f8a784a6e2b64b2b8678060ef0c7b0797))
* **suggest:** add API technology detection — GraphQL, gRPC, tRPC, OpenAPI ([#309](https://github.com/dallay/agentsync/issues/309)) ([7bae96b](https://github.com/dallay/agentsync/commit/7bae96bc3e2c62a36a0068ff4411edc1d49471bc)), closes [#301](https://github.com/dallay/agentsync/issues/301)
* symlink entire skills directory instead of individual skill entries ([#261](https://github.com/dallay/agentsync/issues/261)) ([c645fa0](https://github.com/dallay/agentsync/commit/c645fa06064f7eb4b1efd87841751e302ca61ccd))
* update actions/checkout version to v6 in CI and release workflows ([34a6a7d](https://github.com/dallay/agentsync/commit/34a6a7d112885ca1545805ad6bfc4d5f6f3fa0b2))
* update first-interaction action version and enhance greeting messages in workflow ([29b3657](https://github.com/dallay/agentsync/commit/29b3657f367aa42b68644d5b9b89c68324f6ea20))
* update Rust toolchain version in release workflow ([0485d00](https://github.com/dallay/agentsync/commit/0485d006bfaadb3a19c6ff0c59649d04cc2f964c))


### Bug Fixes

* add `checks: write` permission for rustsec/audit-check ([#204](https://github.com/dallay/agentsync/issues/204)) ([a3cef14](https://github.com/dallay/agentsync/commit/a3cef1438dda015b998ec37faec308e4c1765a40))
* **agentsync:** correct symlink destination in config and improve prepare script for cross-platform compatibility ([a9c6039](https://github.com/dallay/agentsync/commit/a9c6039b261b52800339be497cb0c32acef3a422))
* **ci:** correct quoting and escaping for regex that verifies packaged binary executable bit ([35a957e](https://github.com/dallay/agentsync/commit/35a957ef8b290743ff25d3d8a0370b15a8a5e62c))
* **ci:** ensure agentsync binary is executable and validate before publish ([78b47dc](https://github.com/dallay/agentsync/commit/78b47dc86ce53b390a81e6f532b65281d624eb97))
* **ci:** grant checks:write permission to audit job ([#196](https://github.com/dallay/agentsync/issues/196)) ([af78e34](https://github.com/dallay/agentsync/commit/af78e3449bb6df5894338fa2cae30df7d5210036))
* **ci:** skip contributor-report for bot-authored PRs ([414b465](https://github.com/dallay/agentsync/commit/414b46555a276c2c443363dd09609d31740762e8))
* **ci:** sync pnpm-lock.yaml and migrate devDependencies to catalog ([d1079bf](https://github.com/dallay/agentsync/commit/d1079bf3f4ad09d31f97c73549e0741382a8a2c5))
* **ci:** update tar permission regex to correctly validate owner execute bit for packaged binary ([544bfa8](https://github.com/dallay/agentsync/commit/544bfa817231578cedc00c60689f78b65306dd30))
* **config:** update site and base settings in Astro config; bump @astrojs/starlight to 0.37.4 ([60564f5](https://github.com/dallay/agentsync/commit/60564f51bb5e761452fd78e92cf7d0e0c5d2babb))
* **config:** update site URL to dallay.github.io/agentsync in Astro config ([13a2957](https://github.com/dallay/agentsync/commit/13a295721560a76a9487c6d217938ae717648508))
* **deps:** downgrade @astrojs/starlight to 0.37.3; update pnpm lockfile with agentsync 1.14.1 optional dependencies ([9e24dfc](https://github.com/dallay/agentsync/commit/9e24dfc230bd3f7d9d30d94c26e5d5c552f4cd7c))
* **deps:** update cargo major upgrades ([2841cdf](https://github.com/dallay/agentsync/commit/2841cdf0c9eff4e27cf87cdf3fb300dcb9b47555))
* **deps:** update major upgrades ([#243](https://github.com/dallay/agentsync/issues/243)) ([abfaca4](https://github.com/dallay/agentsync/commit/abfaca44cac466759120253983e6f270636bc153))
* **docker:** remove pinned apk versions to fix build failure ([702f6c3](https://github.com/dallay/agentsync/commit/702f6c31a3ed8598afe4bd86a3783d6bb97e86c8))
* **docs:** improve sidebar active menu item contrast ([#153](https://github.com/dallay/agentsync/issues/153)) ([b90c50c](https://github.com/dallay/agentsync/commit/b90c50c6b051ec70737ccc6d986f92459b41e5a5))
* **greetings:** update action input keys to use underscores and switch to double quotes ([c99ecc9](https://github.com/dallay/agentsync/commit/c99ecc97f2b351f20181c6bd9f7daff9cb6d8af9))
* improve wizard gitignore workflows and documentation ([#278](https://github.com/dallay/agentsync/issues/278)) ([8d8c44c](https://github.com/dallay/agentsync/commit/8d8c44c009446bb4c5862ffcdf4119f29d5744b8))
* keep a single backup file per destination ([16a057a](https://github.com/dallay/agentsync/commit/16a057ac0c0f451f4ceeb5f7155058d96be94de0))
* **linker:** streamline dry-run directory creation logging ([b2d5b30](https://github.com/dallay/agentsync/commit/b2d5b304f4e10539b39f00d4c35a80dca9d9c077))
* make JSON MCP output ordering deterministic ([#141](https://github.com/dallay/agentsync/issues/141)) ([f308f2f](https://github.com/dallay/agentsync/commit/f308f2f880b73bcba77b75da538efcad059035d2))
* **opencode:** use standard opencode.json path and add schema validation ([fab593b](https://github.com/dallay/agentsync/commit/fab593b34d5c2c07078efc8bf84a4f23dc038168))
* path traversal vulnerability in symlink destinations ([#280](https://github.com/dallay/agentsync/issues/280)) ([6a72530](https://github.com/dallay/agentsync/commit/6a72530e45c5c0ce0c05c79354b04afc87fcdc2e))
* preserve existing skills symlink layouts in init wizard ([#262](https://github.com/dallay/agentsync/issues/262)) ([e81b4c5](https://github.com/dallay/agentsync/commit/e81b4c5e6293d9af929697b8b29d3a6982625ba8))
* remove deprecated CLI tests using cargo_bin ([680893e](https://github.com/dallay/agentsync/commit/680893e4f6816a6870fb6813b3152842591fcdb2))
* **renovate:** add schema, unify schedules, enable vulnerability alerts, and refine grouping ([99786aa](https://github.com/dallay/agentsync/commit/99786aa75bfd2604218a9be39fb0c096513729d1))
* **renovate:** remove  top-level key to satisfy Renovate config schema ([d9bd246](https://github.com/dallay/agentsync/commit/d9bd24679cade28b4eba9941f6f74ae4caac6437))
* replace dtolnay/rust-action with correct rust-toolchain action in CI ([59fd667](https://github.com/dallay/agentsync/commit/59fd6670b8956ec387eceaa8c394913d2d6327ef))
* resolve clippy warnings and formatting issues ([60a7674](https://github.com/dallay/agentsync/commit/60a767478d96f5428f2f8a41cf5004bf5b7696f8))
* **scripts:** avoid TOCTOU by updating files via file descriptor ([#68](https://github.com/dallay/agentsync/issues/68)) ([b130af5](https://github.com/dallay/agentsync/commit/b130af516d59b7cbb06ba999f57483abea01a824))
* **setup:** skip agents:sync step in CI environments ([da3e7e7](https://github.com/dallay/agentsync/commit/da3e7e7133f5a2d65311600e0ed3bd8924c229a5))
* simplify backup naming to use fixed .bak extension ([#181](https://github.com/dallay/agentsync/issues/181)) ([a915697](https://github.com/dallay/agentsync/commit/a91569775fa046484b3f3104f8de55676c357dda))
* simplify Cargo.toml version replacement and add debug logs ([178a7ca](https://github.com/dallay/agentsync/commit/178a7ca548d428d6b7bed0922c15e3fe3efe721a))
* **skills:** use provider_skill_id for suggest --install resolution ([#315](https://github.com/dallay/agentsync/issues/315)) ([dc2b4ac](https://github.com/dallay/agentsync/commit/dc2b4ac9334970c61458b5de760e9fe3c08be6ec))
* surface nested-glob walk errors ([0e21606](https://github.com/dallay/agentsync/commit/0e21606f46bc61b600342024875b20b66da0ec09))
* sync release-please config to bump all npm versions automatically ([3c35bb5](https://github.com/dallay/agentsync/commit/3c35bb59d283911c60967bfc17c99f51dbf2e351))
* **sync-optional-deps:** handle missing package.json and safely update file in place ([ad95603](https://github.com/dallay/agentsync/commit/ad95603d041f04d709876ac26006cf6b8c9e7aee))
* update bytes crate to v1.11.1 to resolve security vulnerability ([#128](https://github.com/dallay/agentsync/issues/128)) ([dc863ea](https://github.com/dallay/agentsync/commit/dc863ea43ca5ba9cebb7da567c5673d0810e7732))
* update Docker base image to 22.04 and add cleanup for Docker resources in CI ([#138](https://github.com/dallay/agentsync/issues/138)) ([97cc5a3](https://github.com/dallay/agentsync/commit/97cc5a369b5fb459ab37592629e5eed9b85c6f32))
* update release-please version to 1.30.0 ([57ef42b](https://github.com/dallay/agentsync/commit/57ef42b4f4532f15d56f98cc7eb50e984eb17769))
* update release-please-action to googleapis/release-please-action@v4.4.0 ([b30474d](https://github.com/dallay/agentsync/commit/b30474d4fe30059908ff046b0ee37380211a1d35))
* update release-please-action to v4.1.1 (e4dc86b) ([0c7b165](https://github.com/dallay/agentsync/commit/0c7b1651f7ec61d2eb53cdf472ba891e625e512a))
* use plural .opencode/skills/ directory for OpenCode ([#209](https://github.com/dallay/agentsync/issues/209)) ([ecf7c9e](https://github.com/dallay/agentsync/commit/ecf7c9e5d6ae2e08c592128d8fe6db7b998d17c2))
* use release-please@^17.3.0 instead of ^19.0.0 ([5149476](https://github.com/dallay/agentsync/commit/51494763b9dc362789f1e81c97ddc11db3bda147))
* use stable version tags for GitHub Actions ([#112](https://github.com/dallay/agentsync/issues/112)) ([753f88c](https://github.com/dallay/agentsync/commit/753f88c72da79b4286a392b819cad02ffcd4ebe6))


### Performance

* Deduplicate MCP shared paths and skip redundant writes ([#227](https://github.com/dallay/agentsync/issues/227)) ([5edafc7](https://github.com/dallay/agentsync/commit/5edafc7f540eea395caa6144dc39da066cf05b64))
* implement caching for NestedGlob and project root ([#293](https://github.com/dallay/agentsync/issues/293)) ([039a868](https://github.com/dallay/agentsync/commit/039a86827fb20c07b907a9ace47e2a62c25a3f7c))
* implement content-check for gitignore updates ([#263](https://github.com/dallay/agentsync/issues/263)) ([5ec9fbe](https://github.com/dallay/agentsync/commit/5ec9fbe4a326b51f0e26e40cfc5de8e0834cebb3))
* implement I/O and compression caching in Linker ([fd71b66](https://github.com/dallay/agentsync/commit/fd71b66792ec8db772bd6b10e19601d102e9d87f))
* optimize AGENTS.md compression by reducing allocations ([#157](https://github.com/dallay/agentsync/issues/157)) ([3bc989b](https://github.com/dallay/agentsync/commit/3bc989b89c878d2a11b021853d4449d0fe8144f3))
* optimize configuration management and serialization ([be830a7](https://github.com/dallay/agentsync/commit/be830a70accbcd15122214ea6b5e074ad2e77b55))
* optimize configuration management using BTreeMap ([f5fa2d7](https://github.com/dallay/agentsync/commit/f5fa2d7c94678eca29fc2c34136a3fe02e8fa186))
* optimize gitignore entry generation ([#115](https://github.com/dallay/agentsync/issues/115)) ([9b82489](https://github.com/dallay/agentsync/commit/9b8248944a79e69c8f00ac286ef4b5df8646f27c))
* Optimize glob pattern matching in `linker.rs` ([#76](https://github.com/dallay/agentsync/issues/76)) ([5b48c0a](https://github.com/dallay/agentsync/commit/5b48c0a14a66e26f6319ee9b864371b2da678d73))
* optimize I/O, compression caching, and dry-run messaging ([f04c0f7](https://github.com/dallay/agentsync/commit/f04c0f7fb141ad4762befff6e2871510a98d7f37))
* optimize Linker with compression and I/O caching ([#176](https://github.com/dallay/agentsync/issues/176)) ([7c6f190](https://github.com/dallay/agentsync/commit/7c6f190fff780e84f42ca2a18aa8b0e39a32a225))
* optimize MCP config generation by avoiding redundant deep clones ([#132](https://github.com/dallay/agentsync/issues/132)) ([067bee8](https://github.com/dallay/agentsync/commit/067bee80547ba4893a32c45ee945d735297d2589))
* optimize MCP configuration generation and merging ([#214](https://github.com/dallay/agentsync/issues/214)) ([6242318](https://github.com/dallay/agentsync/commit/62423182a4c4772083415d5dc44eb5b01e105936))
* optimize nested-glob traversal by skipping excluded directories ([783449a](https://github.com/dallay/agentsync/commit/783449a4abc3614fbd3e07a466ca53010e7281ef))
* refine Linker caching and dry-run messaging ([23c345c](https://github.com/dallay/agentsync/commit/23c345cc7d7e6e8414f0ba6ecfb4bd58cbc9776c))
* skip redundant I/O in write_compressed_agents_md ([#240](https://github.com/dallay/agentsync/issues/240)) ([9fcd4ae](https://github.com/dallay/agentsync/commit/9fcd4ae3fce2e75ff1bdeea30bb9911dedd88782))


### Documentation

* add AGENTS.md for build, lint, and test commands ([2d3f1a4](https://github.com/dallay/agentsync/commit/2d3f1a4ba6df11866fdd61d05e467bf4603826ef))
* add agentsync-docs workspace and npm scripts for documentation site ([d954b19](https://github.com/dallay/agentsync/commit/d954b1939f41027375f115ba7ff732c6c9846186))
* Add clean command to README usage section ([bea06cf](https://github.com/dallay/agentsync/commit/bea06cf17a65fd4bbfd449f53ecd4d18a96912f2))
* add comprehensive installation instructions to README ([3459052](https://github.com/dallay/agentsync/commit/34590521ceb82a5a2548c675f60382d85d39adae))
* add comprehensive installation instructions with MD022/MD031 fixes ([f7d7f19](https://github.com/dallay/agentsync/commit/f7d7f19cf7d4cf15fb06397a8b049c39eab70a88))
* add git hook automation guide for apply ([#281](https://github.com/dallay/agentsync/issues/281)) ([be4660d](https://github.com/dallay/agentsync/commit/be4660de94ae89bef059bc6e3d26910a0cabfa7f))
* add initial README with usage, configuration, and contribution guidelines ([b03390d](https://github.com/dallay/agentsync/commit/b03390dedaeaadd3b3c7755199adc70f04e11e70))
* add managed agent config layout section to wizard-generated AGENTS.md ([705836b](https://github.com/dallay/agentsync/commit/705836b58c6ddd5d8245d0b35ba2951e4b2f8cc7))
* Add missing community standard files ([#150](https://github.com/dallay/agentsync/issues/150)) ([aa62397](https://github.com/dallay/agentsync/commit/aa62397837ccc980176ac91558530d5966cc66fa))
* add project logo to README; update favicon with new design ([b099034](https://github.com/dallay/agentsync/commit/b099034294025020b8fe661c0cb0ae025a426c51))
* address PR feedback and fix docs build ([f23a1fe](https://github.com/dallay/agentsync/commit/f23a1fe962f357c0e1e4084d3a9ae7831005d615))
* address PR feedback and unify CLI flags ([328fa21](https://github.com/dallay/agentsync/commit/328fa21f7b33686419f6fdf70301098c0caf2ea9))
* Audit and update all project documentation ([e8ba33e](https://github.com/dallay/agentsync/commit/e8ba33e8ddd8e38217a902eca0d3ab9898a6d9f3))
* audit and update documentation for CLI accuracy and mono-repo structure ([#104](https://github.com/dallay/agentsync/issues/104)) ([cd04aec](https://github.com/dallay/agentsync/commit/cd04aec45bbeec8fe13780913518ac419dbc824a))
* audit and update monorepo documentation for CLI accuracy ([a021344](https://github.com/dallay/agentsync/commit/a021344a81e1a096a1550c8b94c0324b57dbb85f))
* comprehensive documentation audit and monorepo updates ([0b1c4e2](https://github.com/dallay/agentsync/commit/0b1c4e2abf152c650631812f8cb43eb27b003aec))
* comprehensive documentation audit and update ([#255](https://github.com/dallay/agentsync/issues/255)) ([7faee1d](https://github.com/dallay/agentsync/commit/7faee1d5b9a1e810c9e667425bc12ca9e846fbc0))
* Correct OpenCode MCP path in README ([#77](https://github.com/dallay/agentsync/issues/77)) ([8783592](https://github.com/dallay/agentsync/commit/8783592bcb7ead428d9c0fc2468926937ac04136))
* enhance README.md with improved installation instructions and checksum verification ([#152](https://github.com/dallay/agentsync/issues/152)) ([80c46c6](https://github.com/dallay/agentsync/commit/80c46c6165876c4649f948b6d00b95a2a739d086))
* expand skills documentation and agent support ([#95](https://github.com/dallay/agentsync/issues/95)) ([5beae14](https://github.com/dallay/agentsync/commit/5beae142f951cbb5369a140a99fd346576fd0d26))
* finalize address of PR feedback and refine architecture detection ([3b86f6e](https://github.com/dallay/agentsync/commit/3b86f6e4b3e87dcc8b8347f7c9ecab5637e7167d))
* fix changelog ordering and multiple documentation inconsistencies ([#308](https://github.com/dallay/agentsync/issues/308)) ([2ccca0b](https://github.com/dallay/agentsync/commit/2ccca0b949598924f11f025f36f7a9d91a46d73d))
* fix JSON formatting in getting started script example ([b3ce430](https://github.com/dallay/agentsync/commit/b3ce43079df04f30aae81bc0ff98eabc70d477a8))
* fix JSON formatting in getting started script example ([e855f55](https://github.com/dallay/agentsync/commit/e855f551995eed9a24d07d0f2435274735094d2b))
* improve accuracy of symlink-contents description in README.md ([6f10f58](https://github.com/dallay/agentsync/commit/6f10f58145e3f32e9538d18c9e154d5cac072cd7))
* improve accuracy of symlink-contents description in README.md ([c905380](https://github.com/dallay/agentsync/commit/c90538055053881f48484e2d853ad2177180edb4))
* improve formatting and clarity in proposal, spec, and tasks documentation ([93d5eb3](https://github.com/dallay/agentsync/commit/93d5eb3883c1bebd75289f362ec2f3b469f064e2))
* Improve project documentation ([2cae016](https://github.com/dallay/agentsync/commit/2cae016de13d4a96e7551af2d994f031b7fbc771))
* improve README formatting and clarify MCP and target type sections ([a63df17](https://github.com/dallay/agentsync/commit/a63df17545943b7ce761b6cfd7b638cd18bf0386))
* mark TASK-07 as complete in tasks.md ([cca30e6](https://github.com/dallay/agentsync/commit/cca30e6c82adee247c3e198f005c7dc25d633c09))
* refine Bun and Yarn installation instructions in README ([0baabb1](https://github.com/dallay/agentsync/commit/0baabb18fc5835066755e7f7b3c14184664d9ca1))
* remove unimplemented agentsync skill list command ([#126](https://github.com/dallay/agentsync/issues/126)) ([2b090c7](https://github.com/dallay/agentsync/commit/2b090c76b017e4e518c5f440a75c0f6969dec0cb))
* separate global install from one-off execution in README ([8fcb5ce](https://github.com/dallay/agentsync/commit/8fcb5ce2a989b0504a64d49166151bd6222b70de))
* **specs:** add retrospecs for core modules ([#283](https://github.com/dallay/agentsync/issues/283)) ([9f8878b](https://github.com/dallay/agentsync/commit/9f8878b5a72d1210b2dd1228cfc1e1e30deac579))
* synchronize documentation with Rust source code ([#311](https://github.com/dallay/agentsync/issues/311)) ([820a396](https://github.com/dallay/agentsync/commit/820a3966535563e290b0ba03974a818ab78e4694))
* unify project directory flag to --project-root ([0ebb993](https://github.com/dallay/agentsync/commit/0ebb993a462592db365582aac5b4fa6b8d470e25))
* update OpenCode documentation reference in agent table ([ffe5b5e](https://github.com/dallay/agentsync/commit/ffe5b5e2a8a41182dd791a203ca7121da40c0bf2))
* update project structure example in README.md ([758bbdf](https://github.com/dallay/agentsync/commit/758bbdf94bdbdc04d114d04450b52054e69ed692))
* update README.md for accuracy ([#156](https://github.com/dallay/agentsync/issues/156)) ([ab6c304](https://github.com/dallay/agentsync/commit/ab6c304f4c463fccd94495c41b1cd169a8dbb07b))
* update README.md for accuracy ([#75](https://github.com/dallay/agentsync/issues/75)) ([278372e](https://github.com/dallay/agentsync/commit/278372e90292fbcdf88013a2938f8c289835a6e4))
* update README.md for accuracy and formatting ([#159](https://github.com/dallay/agentsync/issues/159)) ([8cb9f19](https://github.com/dallay/agentsync/commit/8cb9f19b2302456f0e4536f7a37ad9af5645e605))
* update README.md for accuracy and include MCP servers ([#136](https://github.com/dallay/agentsync/issues/136)) ([a7a90c6](https://github.com/dallay/agentsync/commit/a7a90c6021ff9eb3a1c2676e5925539cddf9051c))
* update README.md for accuracy and project standards ([#228](https://github.com/dallay/agentsync/issues/228)) ([a1cf760](https://github.com/dallay/agentsync/commit/a1cf760b3abbc0e3c185576bf7afe547e3f40efb))
* update README.md for accuracy and supported flags ([2738d25](https://github.com/dallay/agentsync/commit/2738d25dba188f750a5dc9f7c6a648112f65a73f))
* update README.md for CLI accuracy ([872b1d5](https://github.com/dallay/agentsync/commit/872b1d5be1684e8b1c2d09bfda67db8cd346dbae))
* update README.md for CLI accuracy and standards ([#177](https://github.com/dallay/agentsync/issues/177)) ([9e9fa2d](https://github.com/dallay/agentsync/commit/9e9fa2d18c65b8505a82a996665414468425dde1))
* update README.md for CLI accuracy and supported agents ([#111](https://github.com/dallay/agentsync/issues/111)) ([fec5ad3](https://github.com/dallay/agentsync/commit/fec5ad3d3e6f563b296196bc97322b3b2757e1d4))
* update README.md for CLI accuracy and supported agents ([#162](https://github.com/dallay/agentsync/issues/162)) ([4bddaeb](https://github.com/dallay/agentsync/commit/4bddaeb01b7cbdb98b6726f74ee7f6a6d74779ac))
* update README.md for installation instructions and accuracy ([#143](https://github.com/dallay/agentsync/issues/143)) ([917fb54](https://github.com/dallay/agentsync/commit/917fb544d6e59c51e992ed7bc4247f191be3e4f2))
* Update README.md to include clean command ([8d8221b](https://github.com/dallay/agentsync/commit/8d8221b3077b02340fdd79b9f2058ba534a5a9b3))
* Update README.md with accurate CLI usage ([#84](https://github.com/dallay/agentsync/issues/84)) ([7f3306b](https://github.com/dallay/agentsync/commit/7f3306bbb9fa64c11bbc6ea881c44230e8624eac))
* use professional placeholders for branch and commit examples in README ([5718ca2](https://github.com/dallay/agentsync/commit/5718ca2aee4f573469000b91759cc5574ae91eec))


### Code Refactoring

* centralize nested-glob traversal ([a394af0](https://github.com/dallay/agentsync/commit/a394af08a275170d513163c2483fb7d7732de256))
* **ci:** migrate workflows to dallay/common-actions reusable workflows ([#142](https://github.com/dallay/agentsync/issues/142)) ([6a07053](https://github.com/dallay/agentsync/commit/6a0705385b3b7b0bf69f1dc482f37dcf6e34f73e))
* extract standard MCP config helpers and deduplicate formatter logic ([2a9a025](https://github.com/dallay/agentsync/commit/2a9a02528c0261f15dd2320a1af361d1b781f2f5))


### Continuous Integration

* add labeler config to map paths to repo labels ([84b0d05](https://github.com/dallay/agentsync/commit/84b0d058eaf9b3544be9396218f6f883fe0e2321))
* Add PR title linting workflow ([#71](https://github.com/dallay/agentsync/issues/71)) ([f080e84](https://github.com/dallay/agentsync/commit/f080e84639d5c97caaff393d8a320d051ccd3d55))
* Configure SonarCloud project and organization keys ([4cf4971](https://github.com/dallay/agentsync/commit/4cf4971350f54ccef8bcddb753c1427d19363b9a))
* Ensure make verify-all reports failures correctly ([#110](https://github.com/dallay/agentsync/issues/110)) ([85befaf](https://github.com/dallay/agentsync/commit/85befafd54159b82fa78728b21547801e9aa5f00))
* fix circular dependency issue in NPM publication using --no-optional ([964c2e0](https://github.com/dallay/agentsync/commit/964c2e08b991b24d06efb2add5d3d20aec458df9))
* fix pnpm action version to v4 ([78e14ee](https://github.com/dallay/agentsync/commit/78e14ee98ff767b8576a6be4e0470da810a26eee))
* install pnpm in semantic-release job ([6a5036c](https://github.com/dallay/agentsync/commit/6a5036c5128ec8d8ab70126b33249278ce37fb1e))
* install ripgrep and make packaged binary exec-bit check robust ([83d8f04](https://github.com/dallay/agentsync/commit/83d8f047b7071c0d94a5ed57f0c9d53a31e883fc))
* integrate E2E tests into GitHub Actions workflow ([#134](https://github.com/dallay/agentsync/issues/134)) ([e45a910](https://github.com/dallay/agentsync/commit/e45a9108b8e2091bbe52f7b93ccdc7a78c2b5e76))
* rebuild release workflow and fix all pnpm publication issues ([8e2fa92](https://github.com/dallay/agentsync/commit/8e2fa92156f9a5300bb38a4d2945a8848b7b35eb))
* refactor deploy-docs workflow to use explicit pnpm and Node.js setup steps ([9d6dbaa](https://github.com/dallay/agentsync/commit/9d6dbaa31c979abde8decefb6fd7df91e076ef11))
* **release:** avoid npm workspace parsing during semantic-release (NPM_CONFIG_WORKSPACES=false) ([cc7ae95](https://github.com/dallay/agentsync/commit/cc7ae950a85ca3954a0f772288a211315a05fbc0))
* **release:** install dependencies with pnpm 10.28.0 and cache pnpm store before semantic-release ([9917818](https://github.com/dallay/agentsync/commit/9917818747ddd567eaed2e55e5136d432bd56fc3))
* **release:** remove NPM_CONFIG_WORKSPACES hack; address conflicting npm workspace flags at source ([6baec76](https://github.com/dallay/agentsync/commit/6baec76611f6181e5e94049aa6891bdf3274de3e))
* **release:** run semantic-release via CLI and compute outputs from tags ([61fee27](https://github.com/dallay/agentsync/commit/61fee27a17137ec235077f6ed214b7b84d5e5190))
* use pnpm for all npm publishing jobs ([d131bd1](https://github.com/dallay/agentsync/commit/d131bd1291727aa3aefd46a4ac9e360ba7ab6286))


### Tests

* add comprehensive tests for CLI commands and configuration handling ([e3a645c](https://github.com/dallay/agentsync/commit/e3a645c308bc80e60508f6c1dee37d533c8c2b97))
* add comprehensive tests for CLI commands and configuration handling ([b2e3706](https://github.com/dallay/agentsync/commit/b2e37069ef5ff9f09a189900384ca2112ea6b6e6))
* Add E2E test for real skill installation and improve archive handling ([#118](https://github.com/dallay/agentsync/issues/118)) ([5df093f](https://github.com/dallay/agentsync/commit/5df093f8b64eb948f4e42d4350eb186b914cc2aa))
* improve OpenCode fs_server assertions for clarity and idiomatic checks ([519bd80](https://github.com/dallay/agentsync/commit/519bd8099fd42b2751b84b8721e22a84505ec1a6))


### Chores

* add indexmap as dependency for serde_json in Cargo.lock ([ad8f0e8](https://github.com/dallay/agentsync/commit/ad8f0e83cf5b091fda1596b942deb172369eb1b8))
* add lefthook configuration and enhance scripts for quality gates and dependency management ([d5a7c56](https://github.com/dallay/agentsync/commit/d5a7c5603eb5ff4901dc7d15a5f692b91402d582))
* add Makefile with common JS, Rust, and docs workflow targets ([33f76b8](https://github.com/dallay/agentsync/commit/33f76b8a63e4e679afa739ece11005d27aaf6d9e))
* add pnpm workspace configuration for agentsync package and release catalog ([771b790](https://github.com/dallay/agentsync/commit/771b7903da7303b18e54a32eb528705d8ebc30dd))
* align versions and fix various bugs in init and documentation ([5e0f0e0](https://github.com/dallay/agentsync/commit/5e0f0e004722b24669ec668f3667f3637b3598f5))
* apply security and robustness improvements to update-versions script ([f8fd8af](https://github.com/dallay/agentsync/commit/f8fd8aff9074dfe5ae1f84fd882a991345044866))
* **ci:** refine Renovate config for improved automerge and dependency grouping ([43d1c9a](https://github.com/dallay/agentsync/commit/43d1c9ac2c0d8229afa9517c9d2fb2d1eb26504d))
* **ci:** refine Renovate config for improved automerge and dependency grouping ([76bd9e8](https://github.com/dallay/agentsync/commit/76bd9e84114928046b24dc51ebcb3c4b6c172512))
* **ci:** use stable Rust toolchain in rust-toolchain.toml to support cross installation ([422aaf4](https://github.com/dallay/agentsync/commit/422aaf44171f080dbf4d198830809ce3bf222d9f))
* **config:** migrate config renovate.json ([dcb8167](https://github.com/dallay/agentsync/commit/dcb816757bb8664c5458f60b496833769717ba5d))
* Configure Renovate ([92bd023](https://github.com/dallay/agentsync/commit/92bd0238dffebc7df6320d25514cf3e6a7cdf9a4))
* **deps:** add @dallay/agentsync platform packages v1.8.1 as optional dependencies ([26f888f](https://github.com/dallay/agentsync/commit/26f888f8c3b653474a09858b1ceceafb1234a42a))
* **deps:** add @dallay/agentsync platform packages v1.8.2 as optional dependencies ([3796b44](https://github.com/dallay/agentsync/commit/3796b44162748c93db9126767cdc3b0978294afb))
* **deps:** bump aws-lc-sys in the cargo group across 1 directory ([#213](https://github.com/dallay/agentsync/issues/213)) ([e18d0d2](https://github.com/dallay/agentsync/commit/e18d0d2d2b5b8b6f9bddd565a7a3c7ea609ce284))
* **deps:** bump the npm_and_yarn group across 2 directories with 1 update ([#289](https://github.com/dallay/agentsync/issues/289)) ([0d72b77](https://github.com/dallay/agentsync/commit/0d72b77028142d2ffe8c9178716c3a9bd72cf7b8))
* **deps:** downgrade agentsync optionalDependencies to 1.7.0 ([8c2eb44](https://github.com/dallay/agentsync/commit/8c2eb4498ff18f7bd0db596c64d66792e10230c9))
* **deps:** downgrade optionalDependencies and package version to 1.7.0 ([d1145fc](https://github.com/dallay/agentsync/commit/d1145fc9469e2e9d082e28c0c50c43b5329c28d5))
* **deps:** lock file maintenance ([9a1c8c6](https://github.com/dallay/agentsync/commit/9a1c8c6c4e705e6584ae7e44bd878d8d54736350))
* **deps:** lock file maintenance ([#101](https://github.com/dallay/agentsync/issues/101)) ([7eeb033](https://github.com/dallay/agentsync/commit/7eeb033d2e3efc44843b64bccbfe10b719ef775a))
* **deps:** lock file maintenance ([#120](https://github.com/dallay/agentsync/issues/120)) ([e144957](https://github.com/dallay/agentsync/commit/e1449578083309fb541ef1dcaebe0cd750319393))
* **deps:** lock file maintenance ([#223](https://github.com/dallay/agentsync/issues/223)) ([75f82ed](https://github.com/dallay/agentsync/commit/75f82ed56ecde06e389974949f90df4fda4bde62))
* **deps:** lock file maintenance ([#292](https://github.com/dallay/agentsync/issues/292)) ([244590a](https://github.com/dallay/agentsync/commit/244590a425b437ea597f7a9af8920deeb69e3aa9))
* **deps:** lock file maintenance ([#44](https://github.com/dallay/agentsync/issues/44)) ([ab39881](https://github.com/dallay/agentsync/commit/ab398810d03a4b33d806184a74c383d5a31e49cd))
* **deps:** lock file maintenance ([#48](https://github.com/dallay/agentsync/issues/48)) ([8e30d20](https://github.com/dallay/agentsync/commit/8e30d20ebaa069a9ae645c773a34bf03f2f7f67c))
* **deps:** lock file maintenance ([#59](https://github.com/dallay/agentsync/issues/59)) ([7dbc116](https://github.com/dallay/agentsync/commit/7dbc11631841037685c2a47bf4445b2644d39cbb))
* **deps:** lock file maintenance ([#89](https://github.com/dallay/agentsync/issues/89)) ([f01ad4d](https://github.com/dallay/agentsync/commit/f01ad4d437eb702ea62de4050fc299ca3342a6bf))
* **deps:** update actions/cache action to v4.3.0 ([3be6f52](https://github.com/dallay/agentsync/commit/3be6f52a6e1a656119f9729aaf312d1be64cd9ad))
* **deps:** update actions/cache action to v4.3.0 ([ce6f38f](https://github.com/dallay/agentsync/commit/ce6f38f926feaa48be4654b6036317b651ce774c))
* **deps:** update actions/checkout action to v6.0.2 ([#144](https://github.com/dallay/agentsync/issues/144)) ([366cad9](https://github.com/dallay/agentsync/commit/366cad960f4f598e0e1b636156e5027f701d0855))
* **deps:** update actions/checkout action to v6.0.2 ([#154](https://github.com/dallay/agentsync/issues/154)) ([7e93876](https://github.com/dallay/agentsync/commit/7e9387637b2e7f13ceb7059f85d432c9e6babd33))
* **deps:** update actions/checkout digest to de0fac2 ([#147](https://github.com/dallay/agentsync/issues/147)) ([17b5079](https://github.com/dallay/agentsync/commit/17b50790906a6c475a1d91179ec53b1f49483752))
* **deps:** update actions/create-github-app-token digest to fee1f7d ([#245](https://github.com/dallay/agentsync/issues/245)) ([bc37660](https://github.com/dallay/agentsync/commit/bc376601ed118e3e5c36758456f22c5262d2a81e))
* **deps:** update actions/download-artifact action to v4.3.0 ([a0b1df9](https://github.com/dallay/agentsync/commit/a0b1df9af8a738669323aa67c92ae1fcb62d110b))
* **deps:** update actions/download-artifact action to v4.3.0 ([e97a773](https://github.com/dallay/agentsync/commit/e97a773fd4c862314f1c314323ef8097f97a99dd))
* **deps:** update actions/labeler action to v6 ([#72](https://github.com/dallay/agentsync/issues/72)) ([3d99cbe](https://github.com/dallay/agentsync/commit/3d99cbe2c55cec4e3fc624bfdbca3f1b93cf0088))
* **deps:** update actions/setup-node action to v4.4.0 ([3ca3436](https://github.com/dallay/agentsync/commit/3ca34368a6de7962875c563c129ddd60a74d2401))
* **deps:** update actions/setup-node action to v4.4.0 ([65c3221](https://github.com/dallay/agentsync/commit/65c3221901cd2298bc3dfb867a32aca484624693))
* **deps:** update actions/setup-node digest to 1d0ff46 ([fc0e621](https://github.com/dallay/agentsync/commit/fc0e62119479ef75f3410c3715bce981c42d7d10))
* **deps:** update actions/setup-node digest to 1d0ff46 ([0586884](https://github.com/dallay/agentsync/commit/0586884f29eebe41ff9b67b91489ef171943a031))
* **deps:** update actions/setup-node digest to 53b8394 ([#220](https://github.com/dallay/agentsync/issues/220)) ([788147a](https://github.com/dallay/agentsync/commit/788147a615676770cc333d6f2cc7d1c14b93b23b))
* **deps:** update actions/upload-artifact action to v4.6.2 ([f4f0bc9](https://github.com/dallay/agentsync/commit/f4f0bc99cf7a80b78fdcc05833e0a5b9f4b7deca))
* **deps:** update actions/upload-artifact action to v4.6.2 ([d373cd5](https://github.com/dallay/agentsync/commit/d373cd5b0629e39cfe52a9577bd9535c4b98d4e0))
* **deps:** update alpine docker tag to v3.23 ([4ea707b](https://github.com/dallay/agentsync/commit/4ea707b277a723fcaa7cda0492e6591d46aea94b))
* **deps:** update alpine docker tag to v3.23 ([d7992e8](https://github.com/dallay/agentsync/commit/d7992e86cc48bb8ce762509efa771dfbc1403594))
* **deps:** update cargo dependencies ([#30](https://github.com/dallay/agentsync/issues/30)) ([55abb17](https://github.com/dallay/agentsync/commit/55abb17e620778afd20480d72741667b1eb15de1))
* **deps:** update cargo dependencies ([#320](https://github.com/dallay/agentsync/issues/320)) ([24fc3eb](https://github.com/dallay/agentsync/commit/24fc3eb29881e7f252156bcd726d315ce515cb62))
* **deps:** update cargo dependencies ([#43](https://github.com/dallay/agentsync/issues/43)) ([436aead](https://github.com/dallay/agentsync/commit/436aead2fa7ec6581a0ca489bed42bb78902f00c))
* **deps:** update codecov/codecov-action action to v6 ([#282](https://github.com/dallay/agentsync/issues/282)) ([dc82e0a](https://github.com/dallay/agentsync/commit/dc82e0a198659d92b812cc1d756940f938aa279b))
* **deps:** update cycjimmy/semantic-release-action digest to 17c6867 ([#211](https://github.com/dallay/agentsync/issues/211)) ([f0c1cd4](https://github.com/dallay/agentsync/commit/f0c1cd43ca4b9971d13d7e3c81fe8aa2b4be3bf1))
* **deps:** update cycjimmy/semantic-release-action digest to 1c8dbaa ([#165](https://github.com/dallay/agentsync/issues/165)) ([813f632](https://github.com/dallay/agentsync/commit/813f6329404281a4e4a63c79604a9ac024d952a7))
* **deps:** update cycjimmy/semantic-release-action digest to acb3d1c ([#148](https://github.com/dallay/agentsync/issues/148)) ([fb1f63b](https://github.com/dallay/agentsync/commit/fb1f63b11114cc4d91056db97ef86582c0ce5efe))
* **deps:** update dallay/common-actions digest to ae3cdbb ([#166](https://github.com/dallay/agentsync/issues/166)) ([f25e6cc](https://github.com/dallay/agentsync/commit/f25e6cc3f98f8acd314f46c188c76eee37a86f9f))
* **deps:** update dependency @astrojs/starlight to v0.37.4 ([#85](https://github.com/dallay/agentsync/issues/85)) ([7b29982](https://github.com/dallay/agentsync/commit/7b299824b61e1fb8edf6196deee245236aa28909))
* **deps:** update dependency @astrojs/starlight to v0.37.6 ([#145](https://github.com/dallay/agentsync/issues/145)) ([696a634](https://github.com/dallay/agentsync/commit/696a6349b1ae1052839ad148cd9fc4dcc87b60d9))
* **deps:** update dependency @astrojs/starlight to v0.37.6 ([#155](https://github.com/dallay/agentsync/issues/155)) ([978a4ad](https://github.com/dallay/agentsync/commit/978a4ada35ebe3af1387391ec951d7f1f98feb7b))
* **deps:** update dependency @biomejs/biome to v2.3.13 ([#83](https://github.com/dallay/agentsync/issues/83)) ([1812212](https://github.com/dallay/agentsync/commit/18122127629a0d08a5fc531aa236f0d23d0dc57b))
* **deps:** update dependency @dallay/agentsync to v1.14.0 ([#49](https://github.com/dallay/agentsync/issues/49)) ([0126e90](https://github.com/dallay/agentsync/commit/0126e90e7ae2f42ff553a10948e0347b967109ea))
* **deps:** update dependency @dallay/agentsync to v1.14.5 ([#78](https://github.com/dallay/agentsync/issues/78)) ([2b46d56](https://github.com/dallay/agentsync/commit/2b46d5613cec8c64f6a233b13c2bbf30f88ff719))
* **deps:** update dependency @dallay/agentsync to v1.19.0 ([#99](https://github.com/dallay/agentsync/issues/99)) ([977c093](https://github.com/dallay/agentsync/commit/977c093d54ff12f208445b3a1b722c4bdfdba8c3))
* **deps:** update dependency @dallay/agentsync to v1.23.0 ([#119](https://github.com/dallay/agentsync/issues/119)) ([b3fa994](https://github.com/dallay/agentsync/commit/b3fa9942ebccde321be076d480f3c1f04f68294c))
* **deps:** update dependency @dallay/agentsync to v1.24.0 ([#130](https://github.com/dallay/agentsync/issues/130)) ([c802e6a](https://github.com/dallay/agentsync/commit/c802e6a5d7be46f11ea3bad22c55c7245ee52c41))
* **deps:** update dependency @dallay/agentsync to v1.27.1 ([#146](https://github.com/dallay/agentsync/issues/146)) ([6052571](https://github.com/dallay/agentsync/commit/60525710b7d4b0dc39be4952edf061a00431a77e))
* **deps:** update dependency @dallay/agentsync to v1.27.2 ([#158](https://github.com/dallay/agentsync/issues/158)) ([9051e28](https://github.com/dallay/agentsync/commit/9051e286dc8f4d93694049c0c8416484e8d5da7d))
* **deps:** update dependency @dallay/agentsync to v1.29.0 ([#167](https://github.com/dallay/agentsync/issues/167)) ([68eb89f](https://github.com/dallay/agentsync/commit/68eb89fdcb45dc8b7f04eb791f087cb5c62ab493))
* **deps:** update dependency @dallay/agentsync to v1.29.0 ([#202](https://github.com/dallay/agentsync/issues/202)) ([86b8f3a](https://github.com/dallay/agentsync/commit/86b8f3a79eff0271cccac780931e02b4e0334e15))
* **deps:** update dependency @dallay/agentsync to v1.34.0 ([#250](https://github.com/dallay/agentsync/issues/250)) ([7aa37c6](https://github.com/dallay/agentsync/commit/7aa37c6e2b329197595289f26fcf6f651377045c))
* **deps:** update dependency @dallay/agentsync to v1.37.0 ([#291](https://github.com/dallay/agentsync/issues/291)) ([b4e2fb8](https://github.com/dallay/agentsync/commit/b4e2fb846d19d973f3b423d25c46c3cb6a4e6afa))
* **deps:** update dependency @dallay/agentsync-linux-x64 to v1.28.0 ([#161](https://github.com/dallay/agentsync/issues/161)) ([ba6593f](https://github.com/dallay/agentsync/commit/ba6593f6930d8edd1f529bdb09e966445359ff42))
* **deps:** update dependency @dallay/agentsync-linux-x64 to v1.7.0 ([58dfbd4](https://github.com/dallay/agentsync/commit/58dfbd4bfb0f39e48ea3b5b98eccb66f03287932))
* **deps:** update dependency @dallay/agentsync-linux-x64 to v1.7.0 ([b28eb2b](https://github.com/dallay/agentsync/commit/b28eb2b774890d73f511ea2dc37a6b4066539b6f))
* **deps:** update dependency @iconify/json to v2.2.458 ([#294](https://github.com/dallay/agentsync/issues/294)) ([0cc22fe](https://github.com/dallay/agentsync/commit/0cc22fe236db2ee9de30e7543d8da8152c70d3b0))
* **deps:** update dependency astro to v5.17.3 ([#191](https://github.com/dallay/agentsync/issues/191)) ([ca24e2b](https://github.com/dallay/agentsync/commit/ca24e2b5ef2a0e7312b9e30955cc7d06401677d6))
* **deps:** update dependency astro to v5.18.0 ([f8b5c94](https://github.com/dallay/agentsync/commit/f8b5c947322547e267794d364f70df5e2a7881e1))
* **deps:** update dependency astro to v5.18.1 ([#232](https://github.com/dallay/agentsync/issues/232)) ([1c328b2](https://github.com/dallay/agentsync/commit/1c328b2323f622ac2ed8c069007a9259af989bef))
* **deps:** update dependency node to v24 ([#58](https://github.com/dallay/agentsync/issues/58)) ([3406098](https://github.com/dallay/agentsync/commit/3406098cc8d2f6f402207ef0088ee37a5e5ed1cb))
* **deps:** update devdependencies ([#122](https://github.com/dallay/agentsync/issues/122)) ([b863b3a](https://github.com/dallay/agentsync/commit/b863b3a14eaa9b48b1146a27dad8dbe8dbc74392))
* **deps:** update devdependencies ([#206](https://github.com/dallay/agentsync/issues/206)) ([f8508af](https://github.com/dallay/agentsync/commit/f8508aff3b9d301143f5396c50bcb43497c9d9f1))
* **deps:** update devdependencies ([#238](https://github.com/dallay/agentsync/issues/238)) ([1154a97](https://github.com/dallay/agentsync/commit/1154a97f022370a8f760716f1a23e670d9ef6d0b))
* **deps:** update docker/build-push-action action to v6.18.0 ([34f336b](https://github.com/dallay/agentsync/commit/34f336b3f9463576b2c2f2dcd5655c77d8b63578))
* **deps:** update docker/build-push-action action to v6.18.0 ([3276fce](https://github.com/dallay/agentsync/commit/3276fce5616ad23249dcc07ff4f804881856be0b))
* **deps:** update docker/login-action action to v3.6.0 ([846462b](https://github.com/dallay/agentsync/commit/846462b403995021cfdfe72aee687853154aa05b))
* **deps:** update docker/login-action action to v3.6.0 ([1f6ae53](https://github.com/dallay/agentsync/commit/1f6ae534465c5898a17b791280dca852706811a0))
* **deps:** update docker/login-action action to v4.1.0 ([#295](https://github.com/dallay/agentsync/issues/295)) ([4fb81a5](https://github.com/dallay/agentsync/commit/4fb81a58ee3412fc85d045b5b662cca25017ca79))
* **deps:** update docker/metadata-action action to v5.10.0 ([77658ba](https://github.com/dallay/agentsync/commit/77658ba7c1c05b72a66f04dfbf0a3dc3b7fe8404))
* **deps:** update docker/metadata-action action to v5.10.0 ([7ac0711](https://github.com/dallay/agentsync/commit/7ac071181e7cc813faccbbea36ff5ba4c2176a84))
* **deps:** update docker/setup-buildx-action action to v3.12.0 ([1561d52](https://github.com/dallay/agentsync/commit/1561d5290fc6de961f411b44cb54d498cd755af7))
* **deps:** update docker/setup-buildx-action action to v3.12.0 ([a284d39](https://github.com/dallay/agentsync/commit/a284d397caa0da5db98e9a959b44b57cce806227))
* **deps:** update docker/setup-qemu-action action to v3.7.0 ([ec99fe2](https://github.com/dallay/agentsync/commit/ec99fe20c9dddad93da04bb2ff0018825787447a))
* **deps:** update docker/setup-qemu-action action to v3.7.0 ([7181c42](https://github.com/dallay/agentsync/commit/7181c4279be2dfe6aed397e3b937a4f56dd0b03a))
* **deps:** update dtolnay/rust-toolchain digest to 3c5f7ea ([#268](https://github.com/dallay/agentsync/issues/268)) ([64a8682](https://github.com/dallay/agentsync/commit/64a8682a787efb32f7737e265dddcfc790365dcc))
* **deps:** update dtolnay/rust-toolchain digest to efa25f7 ([#212](https://github.com/dallay/agentsync/issues/212)) ([6942078](https://github.com/dallay/agentsync/commit/69420781f6b42bb3e156d87aada45f004ba6cfd2))
* **deps:** update dtolnay/rust-toolchain digest to f7ccc83 ([2d5e21a](https://github.com/dallay/agentsync/commit/2d5e21a6c58435df41eb2a13053d0f7a0a837c76))
* **deps:** update dtolnay/rust-toolchain digest to f7ccc83 ([7e12524](https://github.com/dallay/agentsync/commit/7e125245552602d80742133fab504035ed863c74))
* **deps:** update github actions ([#221](https://github.com/dallay/agentsync/issues/221)) ([42a4349](https://github.com/dallay/agentsync/commit/42a43490303f935a802abec2809a0462e0f1cca6))
* **deps:** update github actions ([#244](https://github.com/dallay/agentsync/issues/244)) ([d266a22](https://github.com/dallay/agentsync/commit/d266a22ad0687f250ff83b7f3fd8db4b4abb65b8))
* **deps:** update github actions ([#98](https://github.com/dallay/agentsync/issues/98)) ([1c20b02](https://github.com/dallay/agentsync/commit/1c20b0236efbe135a86e4ba3365ce3e0950987f9))
* **deps:** update major upgrades ([77f54c6](https://github.com/dallay/agentsync/commit/77f54c6c5f628e9d6d3d3b576ddede3e0c035378))
* **deps:** update major upgrades ([0df9a39](https://github.com/dallay/agentsync/commit/0df9a397d57c8ab5cc8e77c838fb32ed994fecc9))
* **deps:** update major upgrades ([48e758f](https://github.com/dallay/agentsync/commit/48e758f01b289544a8e9fc4ca27f5a1ac487f546))
* **deps:** update major upgrades ([#114](https://github.com/dallay/agentsync/issues/114)) ([6087268](https://github.com/dallay/agentsync/commit/608726899ee93da7af3c189107f72a087a49110f))
* **deps:** update major upgrades ([#207](https://github.com/dallay/agentsync/issues/207)) ([f4a0add](https://github.com/dallay/agentsync/commit/f4a0addea4d451660b09f7c9ddeab11436c96ab8))
* **deps:** update major upgrades ([#264](https://github.com/dallay/agentsync/issues/264)) ([af72b18](https://github.com/dallay/agentsync/commit/af72b186bb81ffad06468536b04814454e5a427e))
* **deps:** update node.js to v24.13.1 ([#174](https://github.com/dallay/agentsync/issues/174)) ([904f253](https://github.com/dallay/agentsync/commit/904f253a325678366ce8099878715e84aca944c8))
* **deps:** update node.js to v24.14.0 ([#222](https://github.com/dallay/agentsync/issues/222)) ([e02702a](https://github.com/dallay/agentsync/commit/e02702afa38a99025ec380978b526a34b6f138d8))
* **deps:** update node.js to v24.14.1 ([#267](https://github.com/dallay/agentsync/issues/267)) ([7c49f45](https://github.com/dallay/agentsync/commit/7c49f457cd776062e4a5cd9817d65051d11ab3b7))
* **deps:** update rust crate rand to 0.9 ([#100](https://github.com/dallay/agentsync/issues/100)) ([68ba22a](https://github.com/dallay/agentsync/commit/68ba22ab8c347323c7c2ae159b496d28fdfb25bd))
* **deps:** update rust crate thiserror to v2.0.18 ([#50](https://github.com/dallay/agentsync/issues/50)) ([2a91f1e](https://github.com/dallay/agentsync/commit/2a91f1eee7102b8e642492430b227898b5397317))
* **deps:** update rust crate zip to v8.5.0 ([#285](https://github.com/dallay/agentsync/issues/285)) ([56b5cef](https://github.com/dallay/agentsync/commit/56b5cef976b16aab53b55ea16cc0183f93b10274))
* **deps:** update rust docker tag to v1.92 ([77eed62](https://github.com/dallay/agentsync/commit/77eed622af0b90375c688905fcd6b2a7a7397a47))
* **deps:** update rust docker tag to v1.92 ([1d7d9aa](https://github.com/dallay/agentsync/commit/1d7d9aa12af85fd1726319e469dc8a645569f9e7))
* **deps:** update rust docker tag to v1.93 ([#81](https://github.com/dallay/agentsync/issues/81)) ([3a8899d](https://github.com/dallay/agentsync/commit/3a8899db2e273840be7914ef72b25e48b43f6542))
* **deps:** update rust docker tag to v1.94 ([#286](https://github.com/dallay/agentsync/issues/286)) ([1fa1fbf](https://github.com/dallay/agentsync/commit/1fa1fbfda9df599d40795079661e6da294538185))
* **deps:** update softprops/action-gh-release action to v2.5.0 ([360dd2d](https://github.com/dallay/agentsync/commit/360dd2d432a9ad74a4e3fdc5d20f7cad6c4e639e))
* **deps:** update softprops/action-gh-release action to v2.5.0 ([a51470d](https://github.com/dallay/agentsync/commit/a51470d9f8ec06e14314011f28c8318331f5838f))
* **deps:** update sonarsource/sonarqube-scan-action digest to 299e4b7 ([#284](https://github.com/dallay/agentsync/issues/284)) ([b506483](https://github.com/dallay/agentsync/commit/b506483a0e0e09886d266dfe7aac0400549a42c3))
* **deps:** update toml-related dependencies in Cargo.lock ([cd13c7f](https://github.com/dallay/agentsync/commit/cd13c7f36c3bec70296184af63f6a98976db6aab))
* **docker:** remove version pin for ca-certificates in apk install ([af7a7dd](https://github.com/dallay/agentsync/commit/af7a7dd0a1178a15d36b915cb1e93c4d2d6c30aa))
* **docs:** cleanup docs & components — replace legacy CodeBlock with @astrojs/starlight Code, fix paths, clarify MCP guide, add reduced-motion a11y, trim Cargo keywords ([5d06660](https://github.com/dallay/agentsync/commit/5d06660f96318083331868fbe647222b1332310b))
* **labeler:** update labeler.yml to use changed-files syntax and add pnpm-lock.yaml to backend label ([bff4466](https://github.com/dallay/agentsync/commit/bff44669f3aa492d5d3fd83106f09b2bc10e013b))
* **main:** release 1.31.0 ([#239](https://github.com/dallay/agentsync/issues/239)) ([58d66cd](https://github.com/dallay/agentsync/commit/58d66cdacd3133377cec6c7836025090248db096))
* **main:** release 1.32.0 ([60fe77f](https://github.com/dallay/agentsync/commit/60fe77f26fa2d06ff948255b32bec7e44abd4d87))
* **main:** release 1.33.0 ([29444fd](https://github.com/dallay/agentsync/commit/29444fd26f0cb26724699760fc723c407a2621ac))
* **main:** release 1.33.1 ([#248](https://github.com/dallay/agentsync/issues/248)) ([98aa7e3](https://github.com/dallay/agentsync/commit/98aa7e31b5a75a2d1978d5b788e42d1786e2502b))
* **main:** release 1.34.0 ([#249](https://github.com/dallay/agentsync/issues/249)) ([da5171d](https://github.com/dallay/agentsync/commit/da5171db8e2b2e42504fe436b7f8a589277b051b))
* **main:** release 1.35.0 ([#260](https://github.com/dallay/agentsync/issues/260)) ([fbdb000](https://github.com/dallay/agentsync/commit/fbdb0000570f545f1e7348f3412ce0f23ccd7ffb))
* **main:** release 1.35.1 ([#265](https://github.com/dallay/agentsync/issues/265)) ([cae8ccf](https://github.com/dallay/agentsync/commit/cae8ccf816e81b2b32b37ccceda06945250595b7))
* **main:** release 1.35.2 ([#266](https://github.com/dallay/agentsync/issues/266)) ([40a0283](https://github.com/dallay/agentsync/commit/40a0283a3506c9fa5e969b4236adea8ae01d0f3e))
* **main:** release 1.36.0 ([#271](https://github.com/dallay/agentsync/issues/271)) ([67096d0](https://github.com/dallay/agentsync/commit/67096d0243024fc5af94ddae338087aed733b66b))
* **main:** release 1.37.0 ([#287](https://github.com/dallay/agentsync/issues/287)) ([c9b4540](https://github.com/dallay/agentsync/commit/c9b45404a2896ba5c14406f51a4d5d26ca331be7))
* **main:** release 1.38.0 ([#290](https://github.com/dallay/agentsync/issues/290)) ([9c41432](https://github.com/dallay/agentsync/commit/9c41432157507732c51133fe8cbc5697984feabe))
* **main:** release 1.39.0 ([#310](https://github.com/dallay/agentsync/issues/310)) ([daa344b](https://github.com/dallay/agentsync/commit/daa344bc5dca388170c0f261b93603e8a0d572e4))
* **main:** release 1.40.0 ([#312](https://github.com/dallay/agentsync/issues/312)) ([0094d36](https://github.com/dallay/agentsync/commit/0094d362673102a9ba2498a42f14b7ab6f84ebb5))
* **main:** release 1.40.1 ([8f62612](https://github.com/dallay/agentsync/commit/8f626123f098449519d0bbd4680ed8173dca97a4))
* **main:** release 1.41.0 ([263fd66](https://github.com/dallay/agentsync/commit/263fd66ea490bfae88815c9ac9e1a16f9eda2306))
* make version update script more robust for Cargo.toml ([2aa7d70](https://github.com/dallay/agentsync/commit/2aa7d70f238a190b86bc34d3a63795dc9f95fd33))
* **makefile:** update agentsync targets and js build command; remove rust-build from all target ([645c76d](https://github.com/dallay/agentsync/commit/645c76df81e09dc9ee9c785c2d09ea701cd74e79))
* **release:** 🔖 1.0.0 [skip ci] ([25f854b](https://github.com/dallay/agentsync/commit/25f854bc1d2a431f81f426f60f644a2199ed0e5b))
* **release:** 🔖 1.1.0 [skip ci] ([c1a347d](https://github.com/dallay/agentsync/commit/c1a347dac49830ddc99bc56b2eac4350903ac962))
* **release:** 🔖 1.1.1 [skip ci] ([5c23095](https://github.com/dallay/agentsync/commit/5c23095edb61185ea0d89c09e9a8ae1e6f59c2e9))
* **release:** 🔖 1.10.0 [skip ci] ([5d6353e](https://github.com/dallay/agentsync/commit/5d6353e6bb08e6b9b9f245939fb624f38ee4d5c8))
* **release:** 🔖 1.11.0 [skip ci] ([040e02f](https://github.com/dallay/agentsync/commit/040e02f0d773e28d6d4ec560f91e94f5bb6581a1))
* **release:** 🔖 1.12.0 [skip ci] ([123c2f8](https://github.com/dallay/agentsync/commit/123c2f817a0f0ffb14cb9a550640c531e3c7a516))
* **release:** 🔖 1.13.0 [skip ci] ([267f4de](https://github.com/dallay/agentsync/commit/267f4de06aa04b208dbab2d0ba15938b330ef5e2))
* **release:** 🔖 1.14.0 [skip ci] ([88c68bc](https://github.com/dallay/agentsync/commit/88c68bc8fa526c1e8f136ec55bcc505f11b3a778))
* **release:** 🔖 1.14.1 [skip ci] ([65be1f1](https://github.com/dallay/agentsync/commit/65be1f15e960168ee29542476f0e90f0ddb98bb8))
* **release:** 🔖 1.14.2 [skip ci] ([daaaf4c](https://github.com/dallay/agentsync/commit/daaaf4c753ec819b6589831ffc8ee36a2ace3c17))
* **release:** 🔖 1.14.3 [skip ci] ([1b2700b](https://github.com/dallay/agentsync/commit/1b2700b6e3c4f52915fd32a399c976d34276107c))
* **release:** 🔖 1.14.4 [skip ci] ([04fb710](https://github.com/dallay/agentsync/commit/04fb710e7e430c15ff91d3c958e69f899d312b30))
* **release:** 🔖 1.14.5 [skip ci] ([3de7076](https://github.com/dallay/agentsync/commit/3de7076952f04329d36225f21190bd5cf2dcdade))
* **release:** 🔖 1.15.0 [skip ci] ([a1e4164](https://github.com/dallay/agentsync/commit/a1e416488a1317afb1377c330d693c2bed0cbb90))
* **release:** 🔖 1.16.0 [skip ci] ([1f90fea](https://github.com/dallay/agentsync/commit/1f90fea372f187b1d057909d485e444bc7f70e06))
* **release:** 🔖 1.17.0 [skip ci] ([143cf03](https://github.com/dallay/agentsync/commit/143cf037fde15bf2a954f7b37512e174b35c75f1))
* **release:** 🔖 1.18.0 [skip ci] ([d234110](https://github.com/dallay/agentsync/commit/d2341105177b39f8e15d1ac71e23d629b05aa126))
* **release:** 🔖 1.19.0 [skip ci] ([63c5a3e](https://github.com/dallay/agentsync/commit/63c5a3e0e77f53c082b348e256dac33ffa5c63aa))
* **release:** 🔖 1.2.0 [skip ci] ([0b7e7ea](https://github.com/dallay/agentsync/commit/0b7e7ea59a97ec46769d82854235b38121f2deec))
* **release:** 🔖 1.20.0 [skip ci] ([8b343bd](https://github.com/dallay/agentsync/commit/8b343bd7b005aba61c0c07c541ca8e7c5af94947))
* **release:** 🔖 1.21.0 [skip ci] ([77d1bdb](https://github.com/dallay/agentsync/commit/77d1bdb28bf1bbd1d103831767369c809d2a52a3))
* **release:** 🔖 1.21.1 [skip ci] ([89515ee](https://github.com/dallay/agentsync/commit/89515eefa6e23011904c43f12d44c072566a13c2))
* **release:** 🔖 1.21.2 [skip ci] ([b05aed7](https://github.com/dallay/agentsync/commit/b05aed778431a208ba1ae85d46e8578cdb0fc2a5))
* **release:** 🔖 1.22.0 [skip ci] ([dc26473](https://github.com/dallay/agentsync/commit/dc264733676e8d44cc23892c79e423a2e4f477ce))
* **release:** 🔖 1.23.0 [skip ci] ([b54a541](https://github.com/dallay/agentsync/commit/b54a541886d7261d7a15a7d549d8173a52e2c8c8))
* **release:** 🔖 1.23.1 [skip ci] ([3d0c2e6](https://github.com/dallay/agentsync/commit/3d0c2e6fff97726e7d0377e48cd7f808630cfa07))
* **release:** 🔖 1.24.0 [skip ci] ([cb06674](https://github.com/dallay/agentsync/commit/cb066745d794ffea6cf805e8ed3bc74374b4ec22))
* **release:** 🔖 1.25.0 [skip ci] ([0c51d9a](https://github.com/dallay/agentsync/commit/0c51d9acaf3688e366dfa03b019658b7f3325b46))
* **release:** 🔖 1.26.0 [skip ci] ([415448d](https://github.com/dallay/agentsync/commit/415448d42afec9230298ba3523a4a529770ee341))
* **release:** 🔖 1.26.1 [skip ci] ([ccdbbae](https://github.com/dallay/agentsync/commit/ccdbbae25d0b6d64bee7f43e525b7be46862f538))
* **release:** 🔖 1.26.2 [skip ci] ([ba183f3](https://github.com/dallay/agentsync/commit/ba183f3804a67d7d53562381bf0d3a7ea480698f))
* **release:** 🔖 1.27.0 [skip ci] ([8c475a2](https://github.com/dallay/agentsync/commit/8c475a28df4bf7b40da85aee3356fa96896504ac))
* **release:** 🔖 1.27.1 [skip ci] ([cea90a1](https://github.com/dallay/agentsync/commit/cea90a1037d76cc8c5b9f7ce13b89f696612d1ea))
* **release:** 🔖 1.27.2 [skip ci] ([bddadd8](https://github.com/dallay/agentsync/commit/bddadd8dcf0a2ea3a9f8748652b43bba77e2d232))
* **release:** 🔖 1.28.0 [skip ci] ([9e71080](https://github.com/dallay/agentsync/commit/9e71080eb0c2603f30f515daa359670afd5424b1))
* **release:** 🔖 1.29.0 [skip ci] ([7e5777e](https://github.com/dallay/agentsync/commit/7e5777e666c0b8af408a867915bfc9ef68415e7c))
* **release:** 🔖 1.3.0 [skip ci] ([001b155](https://github.com/dallay/agentsync/commit/001b1550e61c9f45e9755fa05f7de56839d04406))
* **release:** 🔖 1.30.0 [skip ci] ([568d6e8](https://github.com/dallay/agentsync/commit/568d6e898b36e44a3466ee3ef9a0e830a28c5d10))
* **release:** 🔖 1.4.0 [skip ci] ([d1fef3b](https://github.com/dallay/agentsync/commit/d1fef3b100be6b8f3a7f442317072ec77a5229cd))
* **release:** 🔖 1.5.0 [skip ci] ([7c5384e](https://github.com/dallay/agentsync/commit/7c5384ec08492a20b92b72153833aa1f98395eed))
* **release:** 🔖 1.6.0 [skip ci] ([621b4dd](https://github.com/dallay/agentsync/commit/621b4dd1d85644d6c1ecf3ce6ad76aba26689465))
* **release:** 🔖 1.7.0 [skip ci] ([31af00b](https://github.com/dallay/agentsync/commit/31af00b7fc1bbcaee3f417ff422c3ecf9c0d6505))
* **release:** 🔖 1.8.0 [skip ci] ([7ade01f](https://github.com/dallay/agentsync/commit/7ade01f74760a57b154584b79745c1f5be353925))
* **release:** 🔖 1.8.1 [skip ci] ([5cf2f42](https://github.com/dallay/agentsync/commit/5cf2f425acffe9ef917ecf93050d224407ffa2f1))
* **release:** 🔖 1.8.2 [skip ci] ([89ebe65](https://github.com/dallay/agentsync/commit/89ebe65db13b3abba046112cb89caf668bd9c29d))
* **release:** 🔖 1.8.3 [skip ci] ([28343e5](https://github.com/dallay/agentsync/commit/28343e5b399865c454cd8d8509529e3febc43b85))
* **release:** 🔖 1.9.0 [skip ci] ([182530b](https://github.com/dallay/agentsync/commit/182530bcdeb7429d30529f49aecd317634768658))
* **release:** add GitHub App token generation, support beta/alpha branches, CI node 24, packageManager pnpm@9.5.0 and cross-platform prepare script ([d70e705](https://github.com/dallay/agentsync/commit/d70e705b3c6bb47ba2b8cb131edc007496d56fb3))
* **release:** add script to update project versions and sync optional dependencies ([bc45c57](https://github.com/dallay/agentsync/commit/bc45c57c9ce27db580fb3c960797eb87e808d1a7))
* **release:** automate optionalDependencies bump via semantic-release prepare and git ([722b799](https://github.com/dallay/agentsync/commit/722b799382df026cfe44eb1bd83220cb0b1a0800))
* **release:** bump to 1.11.1 and sync optional deps + update lockfile ([f4b0172](https://github.com/dallay/agentsync/commit/f4b01728dc566dab97338c80a35c05c54118ea30))
* **release:** bump to 1.11.1 and sync optional deps + update lockfile ([568c6cd](https://github.com/dallay/agentsync/commit/568c6cddb06d1763e06e78e116bc5e17736eb8c9))
* **release:** bump version to 1.7.1, update optionalDependencies, add sync-optional-deps script, and adjust npm version in CI ([a2b0740](https://github.com/dallay/agentsync/commit/a2b074086221be2b70f632e9011598caaf53d36c))
* **release:** bump version to 1.8.0, update optionalDependencies, automate version sync, and refine release workflow ([44a4722](https://github.com/dallay/agentsync/commit/44a4722a2d11848fb7191b7227d4ea8aa1d05a97))
* **release:** revert to version 1.7.0, update dependencies, and enhance GitHub App token usage in CI ([816012b](https://github.com/dallay/agentsync/commit/816012b620fbf4ec3f4e9b4e538ba1e331b75c13))
* **release:** update optionalDependencies to 1.8.0 and pin npm@10 in CI ([c872754](https://github.com/dallay/agentsync/commit/c8727543ff92f85ecf89cd9314a6a072bb5d9177))
* remove old Spec-Driven Development scripts and templates ([0a9209c](https://github.com/dallay/agentsync/commit/0a9209c4204496894d0525c433da066f9f5e6a24))
* **setup:** replace shell prepare script with setup.js for git hooks and docs symlink ([36dbec9](https://github.com/dallay/agentsync/commit/36dbec930c3b2ccabf0384d51e8b5d85c5287262))
* update @astrojs/starlight to version 0.38.0 ([06776a6](https://github.com/dallay/agentsync/commit/06776a6ab3684bbaa0a81308c29ebe78ff3f98bf))
* update agentsync optional dependencies to v1.34.0 in pnpm lockfile ([5c2b06a](https://github.com/dallay/agentsync/commit/5c2b06a8cfc4a781da2689409828c4d77399db1f))
* update Cargo.lock after adding is-terminal dependency ([0ef6738](https://github.com/dallay/agentsync/commit/0ef6738828bea189d8a2fc297b45008d414178c4))
* update Node.js version to 24 and switch to pnpm for build and typecheck commands ([1b9baaf](https://github.com/dallay/agentsync/commit/1b9baafd8aa433e753985f52176b7044a0dda893))
* update packaging to set platform-specific agentsync binary in package.json ([#65](https://github.com/dallay/agentsync/issues/65)) ([04b74fa](https://github.com/dallay/agentsync/commit/04b74fa93a397e9bc714db86d8d602fbd9751c91))
* update release workflow to use semantic-release GitHub Action ([1d874c9](https://github.com/dallay/agentsync/commit/1d874c9e222d7e35ce7cc6bb64c6907c73bce284))
* update semantic-release action version and add debug output to release workflow ([2e9e035](https://github.com/dallay/agentsync/commit/2e9e0355d94b253e11dcc6f4785daf55f06ef4cf))
* Update semantic-release-action version in workflow ([#131](https://github.com/dallay/agentsync/issues/131)) ([ab82cc8](https://github.com/dallay/agentsync/commit/ab82cc8971d356377b53d55220141d3a5e87bd94))
* **workspace:** add comment clarifying minimumReleaseAge value in pnpm-workspace.yaml ([0e075bd](https://github.com/dallay/agentsync/commit/0e075bd9b8032e9ab50d6e06c61a889e4bd35ade))

## [1.41.0](https://github.com/dallay/agentsync/compare/v1.40.1...v1.41.0) (2026-04-05)


### Features

* Enhance skill installation with provider ID resolution and UX improvements ([#319](https://github.com/dallay/agentsync/issues/319)) ([21533c2](https://github.com/dallay/agentsync/commit/21533c26955acc5f6c62968d81b529781ab83efd))

## [1.40.1](https://github.com/dallay/agentsync/compare/v1.40.0...v1.40.1) (2026-04-04)


### Bug Fixes

* **skills:** use provider_skill_id for suggest --install resolution ([#315](https://github.com/dallay/agentsync/issues/315)) ([dc2b4ac](https://github.com/dallay/agentsync/commit/dc2b4ac9334970c61458b5de760e9fe3c08be6ec))

## [1.40.0](https://github.com/dallay/agentsync/compare/v1.39.0...v1.40.0) (2026-04-04)


### Features

* **skills:** add agentsync guidance and broaden design recommendations ([#314](https://github.com/dallay/agentsync/issues/314)) ([407de7c](https://github.com/dallay/agentsync/commit/407de7c08576c4a935852dfb843d754af6e636da))


### Documentation

* synchronize documentation with Rust source code ([#311](https://github.com/dallay/agentsync/issues/311)) ([820a396](https://github.com/dallay/agentsync/commit/820a3966535563e290b0ba03974a818ab78e4694))

## [1.39.0](https://github.com/dallay/agentsync/compare/v1.38.0...v1.39.0) (2026-04-03)


### Features

* **suggest:** add 37 technology detections across 9 categories ([541b750](https://github.com/dallay/agentsync/commit/541b750f8a784a6e2b64b2b8678060ef0c7b0797))
* **suggest:** add API technology detection — GraphQL, gRPC, tRPC, OpenAPI ([#309](https://github.com/dallay/agentsync/issues/309)) ([7bae96b](https://github.com/dallay/agentsync/commit/7bae96bc3e2c62a36a0068ff4411edc1d49471bc)), closes [#301](https://github.com/dallay/agentsync/issues/301)


### Documentation

* fix changelog ordering and multiple documentation inconsistencies ([#308](https://github.com/dallay/agentsync/issues/308)) ([2ccca0b](https://github.com/dallay/agentsync/commit/2ccca0b949598924f11f025f36f7a9d91a46d73d))

## [1.37.0](https://github.com/dallay/agentsync/compare/v1.36.0...v1.37.0) (2026-04-01)


### Features

* Implement autoskills discovery and update Windows setup documentation ([#288](https://github.com/dallay/agentsync/issues/288)) ([f6fb8c8](https://github.com/dallay/agentsync/commit/f6fb8c870a4ab4bd9a3b63d140225c002add11a1))


### Documentation

* **specs:** add retrospecs for core modules ([#283](https://github.com/dallay/agentsync/issues/283)) ([9f8878b](https://github.com/dallay/agentsync/commit/9f8878b5a72d1210b2dd1228cfc1e1e30deac579))


### Chores

* **deps:** update rust docker tag to v1.94 ([#286](https://github.com/dallay/agentsync/issues/286)) ([1fa1fbf](https://github.com/dallay/agentsync/commit/1fa1fbfda9df599d40795079661e6da294538185))
* **deps:** update sonarsource/sonarqube-scan-action digest to 299e4b7 ([#284](https://github.com/dallay/agentsync/issues/284)) ([b506483](https://github.com/dallay/agentsync/commit/b506483a0e0e09886d266dfe7aac0400549a42c3))

## [1.36.0](https://github.com/dallay/agentsync/compare/v1.35.2...v1.36.0) (2026-04-01)


### Features

* add repository-based skill suggestions ([#272](https://github.com/dallay/agentsync/issues/272)) ([a534ace](https://github.com/dallay/agentsync/commit/a534ace5b8542cc800489f6a017dce48bd06cd48))
* add wizard agent config layout guidance ([fa435fe](https://github.com/dallay/agentsync/commit/fa435feb0e7afe0532a9d1e24faf878768f9f715))


### Bug Fixes

* improve wizard gitignore workflows and documentation ([#278](https://github.com/dallay/agentsync/issues/278)) ([8d8c44c](https://github.com/dallay/agentsync/commit/8d8c44c009446bb4c5862ffcdf4119f29d5744b8))
* path traversal vulnerability in symlink destinations ([#280](https://github.com/dallay/agentsync/issues/280)) ([6a72530](https://github.com/dallay/agentsync/commit/6a72530e45c5c0ce0c05c79354b04afc87fcdc2e))


### Documentation

* add git hook automation guide for apply ([#281](https://github.com/dallay/agentsync/issues/281)) ([be4660d](https://github.com/dallay/agentsync/commit/be4660de94ae89bef059bc6e3d26910a0cabfa7f))


### Chores

* **deps:** update codecov/codecov-action action to v6 ([#282](https://github.com/dallay/agentsync/issues/282)) ([dc82e0a](https://github.com/dallay/agentsync/commit/dc82e0a198659d92b812cc1d756940f938aa279b))
* **deps:** update dtolnay/rust-toolchain digest to 3c5f7ea ([#268](https://github.com/dallay/agentsync/issues/268)) ([64a8682](https://github.com/dallay/agentsync/commit/64a8682a787efb32f7737e265dddcfc790365dcc))
* **deps:** update node.js to v24.14.1 ([#267](https://github.com/dallay/agentsync/issues/267)) ([7c49f45](https://github.com/dallay/agentsync/commit/7c49f457cd776062e4a5cd9817d65051d11ab3b7))

## [1.35.2](https://github.com/dallay/agentsync/compare/v1.35.1...v1.35.2) (2026-03-29)


### Performance

* implement content-check for gitignore updates ([#263](https://github.com/dallay/agentsync/issues/263)) ([5ec9fbe](https://github.com/dallay/agentsync/commit/5ec9fbe4a326b51f0e26e40cfc5de8e0834cebb3))

## [1.35.1](https://github.com/dallay/agentsync/compare/v1.35.0...v1.35.1) (2026-03-29)


### Chores

* **deps:** update major upgrades ([#264](https://github.com/dallay/agentsync/issues/264)) ([af72b18](https://github.com/dallay/agentsync/commit/af72b186bb81ffad06468536b04814454e5a427e))

## [1.35.0](https://github.com/dallay/agentsync/compare/v1.34.0...v1.35.0) (2026-03-29)


### Features

* symlink entire skills directory instead of individual skill entries ([#261](https://github.com/dallay/agentsync/issues/261)) ([c645fa0](https://github.com/dallay/agentsync/commit/c645fa06064f7eb4b1efd87841751e302ca61ccd))


### Bug Fixes

* keep a single backup file per destination ([16a057a](https://github.com/dallay/agentsync/commit/16a057ac0c0f451f4ceeb5f7155058d96be94de0))
* preserve existing skills symlink layouts in init wizard ([#262](https://github.com/dallay/agentsync/issues/262)) ([e81b4c5](https://github.com/dallay/agentsync/commit/e81b4c5e6293d9af929697b8b29d3a6982625ba8))
* surface nested-glob walk errors ([0e21606](https://github.com/dallay/agentsync/commit/0e21606f46bc61b600342024875b20b66da0ec09))


### Documentation

* comprehensive documentation audit and update ([#255](https://github.com/dallay/agentsync/issues/255)) ([7faee1d](https://github.com/dallay/agentsync/commit/7faee1d5b9a1e810c9e667425bc12ca9e846fbc0))


### Code Refactoring

* centralize nested-glob traversal ([a394af0](https://github.com/dallay/agentsync/commit/a394af08a275170d513163c2483fb7d7732de256))


### Chores

* **deps:** update dependency @dallay/agentsync to v1.34.0 ([#250](https://github.com/dallay/agentsync/issues/250)) ([7aa37c6](https://github.com/dallay/agentsync/commit/7aa37c6e2b329197595289f26fcf6f651377045c))
* update agentsync optional dependencies to v1.34.0 in pnpm lockfile ([5c2b06a](https://github.com/dallay/agentsync/commit/5c2b06a8cfc4a781da2689409828c4d77399db1f))

## [1.34.0](https://github.com/dallay/agentsync/compare/v1.33.1...v1.34.0) (2026-03-28)


### Features

* detect and migrate existing agent skills, commands, and configs during init wizard ([#259](https://github.com/dallay/agentsync/issues/259)) ([a3a9802](https://github.com/dallay/agentsync/commit/a3a980232901e70cc267dd4b72fc10b81df3c229))


### Bug Fixes

* sync release-please config to bump all npm versions automatically ([3c35bb5](https://github.com/dallay/agentsync/commit/3c35bb59d283911c60967bfc17c99f51dbf2e351))


### Chores

* update @astrojs/starlight to version 0.38.0 ([06776a6](https://github.com/dallay/agentsync/commit/06776a6ab3684bbaa0a81308c29ebe78ff3f98bf))

## [1.33.1](https://github.com/dallay/agentsync/compare/v1.33.0...v1.33.1) (2026-03-22)


### Chores

* **deps:** lock file maintenance ([#223](https://github.com/dallay/agentsync/issues/223)) ([75f82ed](https://github.com/dallay/agentsync/commit/75f82ed56ecde06e389974949f90df4fda4bde62))
* **deps:** update github actions ([#244](https://github.com/dallay/agentsync/issues/244)) ([d266a22](https://github.com/dallay/agentsync/commit/d266a22ad0687f250ff83b7f3fd8db4b4abb65b8))

## [1.33.0](https://github.com/dallay/agentsync/compare/v1.32.0...v1.33.0) (2026-03-22)


### Features

* add background version check with local cache ([d6b66e6](https://github.com/dallay/agentsync/commit/d6b66e635a142abb98fc7c32aaac13df5ee88463)), closes [#242](https://github.com/dallay/agentsync/issues/242)


### Bug Fixes

* **deps:** update major upgrades ([#243](https://github.com/dallay/agentsync/issues/243)) ([abfaca4](https://github.com/dallay/agentsync/commit/abfaca44cac466759120253983e6f270636bc153))


### Chores

* update Cargo.lock after adding is-terminal dependency ([0ef6738](https://github.com/dallay/agentsync/commit/0ef6738828bea189d8a2fc297b45008d414178c4))

## [1.32.0](https://github.com/dallay/agentsync/compare/v1.31.0...v1.32.0) (2026-03-22)


### Features

* nested agent context ([#242](https://github.com/dallay/agentsync/issues/242)) ([79bc0fa](https://github.com/dallay/agentsync/commit/79bc0fa5660e09dc799c0b86400b82aeb64bfe53))


### Bug Fixes

* **ci:** skip contributor-report for bot-authored PRs ([414b465](https://github.com/dallay/agentsync/commit/414b46555a276c2c443363dd09609d31740762e8))
* update release-please-action to googleapis/release-please-action@v4.4.0 ([b30474d](https://github.com/dallay/agentsync/commit/b30474d4fe30059908ff046b0ee37380211a1d35))


### Performance

* skip redundant I/O in write_compressed_agents_md ([#240](https://github.com/dallay/agentsync/issues/240)) ([9fcd4ae](https://github.com/dallay/agentsync/commit/9fcd4ae3fce2e75ff1bdeea30bb9911dedd88782))


### Continuous Integration

* Configure SonarCloud project and organization keys ([4cf4971](https://github.com/dallay/agentsync/commit/4cf4971350f54ccef8bcddb753c1427d19363b9a))


### Chores

* **deps:** update actions/create-github-app-token digest to fee1f7d ([#245](https://github.com/dallay/agentsync/issues/245)) ([bc37660](https://github.com/dallay/agentsync/commit/bc376601ed118e3e5c36758456f22c5262d2a81e))
* **deps:** update actions/setup-node digest to 53b8394 ([#220](https://github.com/dallay/agentsync/issues/220)) ([788147a](https://github.com/dallay/agentsync/commit/788147a615676770cc333d6f2cc7d1c14b93b23b))
* **deps:** update devdependencies ([#238](https://github.com/dallay/agentsync/issues/238)) ([1154a97](https://github.com/dallay/agentsync/commit/1154a97f022370a8f760716f1a23e670d9ef6d0b))

## [1.31.0](https://github.com/dallay/agentsync/compare/v1.30.0...v1.31.0) (2026-03-22)


### Features

* add `nested-glob` target type for monorepo/multi-module AGENTS.md discovery ([#234](https://github.com/dallay/agentsync/issues/234)) ([4ea1d59](https://github.com/dallay/agentsync/commit/4ea1d59f7fec6dbf237e1f6dd5abdf3715d5326e))
* migrate from semantic-release to release-please ([#237](https://github.com/dallay/agentsync/issues/237)) ([f531f01](https://github.com/dallay/agentsync/commit/f531f010b74457cd292e7a6d91650b0acc446385))
* Optimize directory iteration and MCP config generation ([#229](https://github.com/dallay/agentsync/issues/229)) ([9a01e2b](https://github.com/dallay/agentsync/commit/9a01e2bab597ce9416b386beaada3a1427247ad7))


### Bug Fixes

* **deps:** update cargo major upgrades ([2841cdf](https://github.com/dallay/agentsync/commit/2841cdf0c9eff4e27cf87cdf3fb300dcb9b47555))
* update release-please version to 1.30.0 ([57ef42b](https://github.com/dallay/agentsync/commit/57ef42b4f4532f15d56f98cc7eb50e984eb17769))
* update release-please-action to v4.1.1 (e4dc86b) ([0c7b165](https://github.com/dallay/agentsync/commit/0c7b1651f7ec61d2eb53cdf472ba891e625e512a))
* use release-please@^17.3.0 instead of ^19.0.0 ([5149476](https://github.com/dallay/agentsync/commit/51494763b9dc362789f1e81c97ddc11db3bda147))


### Performance

* Deduplicate MCP shared paths and skip redundant writes ([#227](https://github.com/dallay/agentsync/issues/227)) ([5edafc7](https://github.com/dallay/agentsync/commit/5edafc7f540eea395caa6144dc39da066cf05b64))
* optimize configuration management and serialization ([be830a7](https://github.com/dallay/agentsync/commit/be830a70accbcd15122214ea6b5e074ad2e77b55))
* optimize configuration management using BTreeMap ([f5fa2d7](https://github.com/dallay/agentsync/commit/f5fa2d7c94678eca29fc2c34136a3fe02e8fa186))


### Documentation

* update README.md for accuracy and project standards ([#228](https://github.com/dallay/agentsync/issues/228)) ([a1cf760](https://github.com/dallay/agentsync/commit/a1cf760b3abbc0e3c185576bf7afe547e3f40efb))


### Chores

* **deps:** update dependency astro to v5.18.0 ([f8b5c94](https://github.com/dallay/agentsync/commit/f8b5c947322547e267794d364f70df5e2a7881e1))
* **deps:** update dependency astro to v5.18.1 ([#232](https://github.com/dallay/agentsync/issues/232)) ([1c328b2](https://github.com/dallay/agentsync/commit/1c328b2323f622ac2ed8c069007a9259af989bef))
* **deps:** update devdependencies ([#206](https://github.com/dallay/agentsync/issues/206)) ([f8508af](https://github.com/dallay/agentsync/commit/f8508aff3b9d301143f5396c50bcb43497c9d9f1))
* **deps:** update github actions ([#221](https://github.com/dallay/agentsync/issues/221)) ([42a4349](https://github.com/dallay/agentsync/commit/42a43490303f935a802abec2809a0462e0f1cca6))
* **deps:** update node.js to v24.14.0 ([#222](https://github.com/dallay/agentsync/issues/222)) ([e02702a](https://github.com/dallay/agentsync/commit/e02702afa38a99025ec380978b526a34b6f138d8))
* remove old Spec-Driven Development scripts and templates ([0a9209c](https://github.com/dallay/agentsync/commit/0a9209c4204496894d0525c433da066f9f5e6a24))

## [1.28.0](https://github.com/dallay/agentsync/compare/v1.27.2...v1.28.0) (2026-02-09)

### ✨ Features

* add GitHub URL conversion for ZIP downloads and implement condition-based waiting skill ([#160](https://github.com/dallay/agentsync/issues/160)) ([86be61b](https://github.com/dallay/agentsync/commit/86be61b94fa83f3d9fc106fb6e6e4714a44fbb47))

### 📝 Documentation

* update README.md for accuracy and formatting ([#159](https://github.com/dallay/agentsync/issues/159)) ([8cb9f19](https://github.com/dallay/agentsync/commit/8cb9f19b2302456f0e4536f7a37ad9af5645e605))

## [1.27.2](https://github.com/dallay/agentsync/compare/v1.27.1...v1.27.2) (2026-02-08)

### 🚀 Performance

* optimize AGENTS.md compression by reducing allocations ([#157](https://github.com/dallay/agentsync/issues/157)) ([3bc989b](https://github.com/dallay/agentsync/commit/3bc989b89c878d2a11b021853d4449d0fe8144f3))

### 📝 Documentation

* update README.md for accuracy ([#156](https://github.com/dallay/agentsync/issues/156)) ([ab6c304](https://github.com/dallay/agentsync/commit/ab6c304f4c463fccd94495c41b1cd169a8dbb07b))

## [1.27.1](https://github.com/dallay/agentsync/compare/v1.27.0...v1.27.1) (2026-02-07)

### 🐛 Bug Fixes

* **docs:** improve sidebar active menu item contrast ([#153](https://github.com/dallay/agentsync/issues/153)) ([b90c50c](https://github.com/dallay/agentsync/commit/b90c50c6b051ec70737ccc6d986f92459b41e5a5))

### 📝 Documentation

* Add missing community standard files ([#150](https://github.com/dallay/agentsync/issues/150)) ([aa62397](https://github.com/dallay/agentsync/commit/aa62397837ccc980176ac91558530d5966cc66fa))
* enhance README.md with improved installation instructions and checksum verification ([#152](https://github.com/dallay/agentsync/issues/152)) ([80c46c6](https://github.com/dallay/agentsync/commit/80c46c6165876c4649f948b6d00b95a2a739d086))
* update README.md for installation instructions and accuracy ([#143](https://github.com/dallay/agentsync/issues/143)) ([917fb54](https://github.com/dallay/agentsync/commit/917fb544d6e59c51e992ed7bc4247f191be3e4f2))

## [1.27.0](https://github.com/dallay/agentsync/compare/v1.26.2...v1.27.0) (2026-02-07)

### ✨ Features

* **mcp:** add Codex MCP support and unify agent alias resolution ([#140](https://github.com/dallay/agentsync/issues/140)) ([0013d71](https://github.com/dallay/agentsync/commit/0013d7116630686d5efa7fe283fa937d2c6f67a1))

### 🐛 Bug Fixes

* make JSON MCP output ordering deterministic ([#141](https://github.com/dallay/agentsync/issues/141)) ([f308f2f](https://github.com/dallay/agentsync/commit/f308f2f880b73bcba77b75da538efcad059035d2))

## [1.26.2](https://github.com/dallay/agentsync/compare/v1.26.1...v1.26.2) (2026-02-07)

### ♻️ Refactors

* **ci:** migrate workflows to dallay/common-actions reusable workflows ([#142](https://github.com/dallay/agentsync/issues/142)) ([6a07053](https://github.com/dallay/agentsync/commit/6a0705385b3b7b0bf69f1dc482f37dcf6e34f73e))

## [1.26.1](https://github.com/dallay/agentsync/compare/v1.26.0...v1.26.1) (2026-02-07)

### 🐛 Bug Fixes

* update Docker base image to 22.04 and add cleanup for Docker resources in CI ([#138](https://github.com/dallay/agentsync/issues/138)) ([97cc5a3](https://github.com/dallay/agentsync/commit/97cc5a369b5fb459ab37592629e5eed9b85c6f32))

## [1.26.0](https://github.com/dallay/agentsync/compare/v1.25.0...v1.26.0) (2026-02-06)

### ✨ Features

* add agentsync doctor command for advanced diagnostics ([#137](https://github.com/dallay/agentsync/issues/137)) ([cc9f040](https://github.com/dallay/agentsync/commit/cc9f040eb57350b6af4ee9549f1f82ddc29ff511))

### 📝 Documentation

* update README.md for accuracy and include MCP servers ([#136](https://github.com/dallay/agentsync/issues/136)) ([a7a90c6](https://github.com/dallay/agentsync/commit/a7a90c6021ff9eb3a1c2676e5925539cddf9051c))

## [1.25.0](https://github.com/dallay/agentsync/compare/v1.24.0...v1.25.0) (2026-02-05)

### ✨ Features

* add '@biomejs/*' to minimumReleaseAgeExclude in pnpm workspace configuration ([76d7da1](https://github.com/dallay/agentsync/commit/76d7da1cb5f49868b4f8159f463515a6e61d4b65))
* add interactive configuration wizard and default agents support ([#133](https://github.com/dallay/agentsync/issues/133)) ([2f3d290](https://github.com/dallay/agentsync/commit/2f3d290343db2cbfc5ee1dcf97ce092c6d48a960))

### 🚀 Performance

* optimize MCP config generation by avoiding redundant deep clones ([#132](https://github.com/dallay/agentsync/issues/132)) ([067bee8](https://github.com/dallay/agentsync/commit/067bee80547ba4893a32c45ee945d735297d2589))

## [1.24.0](https://github.com/dallay/agentsync/compare/v1.23.1...v1.24.0) (2026-02-05)

### ✨ Features

* add ASCII banner to CLI output ([#129](https://github.com/dallay/agentsync/issues/129)) ([b58b28f](https://github.com/dallay/agentsync/commit/b58b28fc4ec42f63ce44bc45b03ac4277fe90e50))

### 📝 Documentation

* remove unimplemented agentsync skill list command ([#126](https://github.com/dallay/agentsync/issues/126)) ([2b090c7](https://github.com/dallay/agentsync/commit/2b090c76b017e4e518c5f440a75c0f6969dec0cb))

## [1.23.1](https://github.com/dallay/agentsync/compare/v1.23.0...v1.23.1) (2026-02-05)

### 🐛 Bug Fixes

* update bytes crate to v1.11.1 to resolve security vulnerability ([#128](https://github.com/dallay/agentsync/issues/128)) ([dc863ea](https://github.com/dallay/agentsync/commit/dc863ea43ca5ba9cebb7da567c5673d0810e7732))

## [1.23.0](https://github.com/dallay/agentsync/compare/v1.22.0...v1.23.0) (2026-02-03)

### ✨ Features

* Add interactive wizard for migrating existing agent configurations ([#117](https://github.com/dallay/agentsync/issues/117)) ([fa33554](https://github.com/dallay/agentsync/commit/fa3355434e93e72a8a418b1bef1839acf7447309))

## [1.22.0](https://github.com/dallay/agentsync/compare/v1.21.2...v1.22.0) (2026-02-03)

### ✨ Features

* skills sh integration ([#123](https://github.com/dallay/agentsync/issues/123)) ([3a2a7ef](https://github.com/dallay/agentsync/commit/3a2a7efde50ea592f01ec31deca67d4fd82b50b8))

## [1.21.2](https://github.com/dallay/agentsync/compare/v1.21.1...v1.21.2) (2026-02-01)

### 🚀 Performance

* optimize gitignore entry generation ([#115](https://github.com/dallay/agentsync/issues/115)) ([9b82489](https://github.com/dallay/agentsync/commit/9b8248944a79e69c8f00ac286ef4b5df8646f27c))

## [1.21.1](https://github.com/dallay/agentsync/compare/v1.21.0...v1.21.1) (2026-02-01)

### 🐛 Bug Fixes

* use stable version tags for GitHub Actions ([#112](https://github.com/dallay/agentsync/issues/112)) ([753f88c](https://github.com/dallay/agentsync/commit/753f88c72da79b4286a392b819cad02ffcd4ebe6))

### 📝 Documentation

* update README.md for CLI accuracy and supported agents ([#111](https://github.com/dallay/agentsync/issues/111)) ([fec5ad3](https://github.com/dallay/agentsync/commit/fec5ad3d3e6f563b296196bc97322b3b2757e1d4))

## [1.21.0](https://github.com/dallay/agentsync/compare/v1.20.0...v1.21.0) (2026-01-31)

### ✨ Features

* enhance variable substitution with logging and robust tests ([30b1025](https://github.com/dallay/agentsync/commit/30b102521c4aa7c7dc9e2ff8259681bdf7a68b44))
* implement variable substitution (templating) for instruction files ([375aabb](https://github.com/dallay/agentsync/commit/375aabb4d022cc55123eaabad61df8434e72e0b7))
* implement variable substitution (templating) for instruction files ([d370f16](https://github.com/dallay/agentsync/commit/d370f167117513d07f8bc1bdf50d44823e37cb2c))

## [1.20.0](https://github.com/dallay/agentsync/compare/v1.19.0...v1.20.0) (2026-01-31)

### ✨ Features

* add GitHub Actions for label management and synchronization ([77e0e08](https://github.com/dallay/agentsync/commit/77e0e08e8708542f9b925266be635c113c84870b))
* enhance issue labeler with word-boundary regex matching ([1341a0d](https://github.com/dallay/agentsync/commit/1341a0df9a7939aeb5a2d3a90cfa970feb829907))
* refine GitHub label management and labeling rules ([90d07e6](https://github.com/dallay/agentsync/commit/90d07e6384451d50bdf66b80c77d0579fa5c4609))

### 📝 Documentation

* add comprehensive installation instructions to README ([3459052](https://github.com/dallay/agentsync/commit/34590521ceb82a5a2548c675f60382d85d39adae))
* add comprehensive installation instructions with MD022/MD031 fixes ([f7d7f19](https://github.com/dallay/agentsync/commit/f7d7f19cf7d4cf15fb06397a8b049c39eab70a88))
* audit and update documentation for CLI accuracy and mono-repo structure ([#104](https://github.com/dallay/agentsync/issues/104)) ([cd04aec](https://github.com/dallay/agentsync/commit/cd04aec45bbeec8fe13780913518ac419dbc824a))
* refine Bun and Yarn installation instructions in README ([0baabb1](https://github.com/dallay/agentsync/commit/0baabb18fc5835066755e7f7b3c14184664d9ca1))
* separate global install from one-off execution in README ([8fcb5ce](https://github.com/dallay/agentsync/commit/8fcb5ce2a989b0504a64d49166151bd6222b70de))

## [1.19.0](https://github.com/dallay/agentsync/compare/v1.18.0...v1.19.0) (2026-01-30)

### ✨ Features

* **release:** build x86_64-unknown-linux-gnu natively instead of using cross ([ef1a2e7](https://github.com/dallay/agentsync/commit/ef1a2e7b18650ede524d6f9883e0ed7e72d0f2ef))

## [1.18.0](https://github.com/dallay/agentsync/compare/v1.17.0...v1.18.0) (2026-01-30)

### ✨ Features

* **ci:** install gcc-12 on ubuntu runners to avoid aws-lc-sys gcc bug ([0847d01](https://github.com/dallay/agentsync/commit/0847d0119b6ccf0d94bd983a978dc18d4d7d14ec))

## [1.17.0](https://github.com/dallay/agentsync/compare/v1.16.0...v1.17.0) (2026-01-30)

### ✨ Features

* add status command to cli ([#96](https://github.com/dallay/agentsync/issues/96)) ([8708f8a](https://github.com/dallay/agentsync/commit/8708f8aa58566826d80f50c83b69a435e94b1a37))

### 📝 Documentation

* expand skills documentation and agent support ([#95](https://github.com/dallay/agentsync/issues/95)) ([5beae14](https://github.com/dallay/agentsync/commit/5beae142f951cbb5369a140a99fd346576fd0d26))

## [1.16.0](https://github.com/dallay/agentsync/compare/v1.15.0...v1.16.0) (2026-01-30)

### ✨ Features

* add Cursor MCP support ([#90](https://github.com/dallay/agentsync/issues/90)) ([c49235e](https://github.com/dallay/agentsync/commit/c49235e08a1c7a215847551090226236758abdff))

## [1.15.0](https://github.com/dallay/agentsync/compare/v1.14.5...v1.15.0) (2026-01-30)

### ✨ Features

* skills sh integration ([#94](https://github.com/dallay/agentsync/issues/94)) ([051908f](https://github.com/dallay/agentsync/commit/051908f88c6c4aa092b1dce74809df2b391ccae8))

### 🚀 Performance

* Optimize glob pattern matching in `linker.rs` ([#76](https://github.com/dallay/agentsync/issues/76)) ([5b48c0a](https://github.com/dallay/agentsync/commit/5b48c0a14a66e26f6319ee9b864371b2da678d73)), closes [#87](https://github.com/dallay/agentsync/issues/87) [#78](https://github.com/dallay/agentsync/issues/78) [#83](https://github.com/dallay/agentsync/issues/83) [#84](https://github.com/dallay/agentsync/issues/84) [#81](https://github.com/dallay/agentsync/issues/81) [#77](https://github.com/dallay/agentsync/issues/77) [#75](https://github.com/dallay/agentsync/issues/75)

### 📝 Documentation

* Correct OpenCode MCP path in README ([#77](https://github.com/dallay/agentsync/issues/77)) ([8783592](https://github.com/dallay/agentsync/commit/8783592bcb7ead428d9c0fc2468926937ac04136))
* update README.md for accuracy ([#75](https://github.com/dallay/agentsync/issues/75)) ([278372e](https://github.com/dallay/agentsync/commit/278372e90292fbcdf88013a2938f8c289835a6e4))
* Update README.md with accurate CLI usage ([#84](https://github.com/dallay/agentsync/issues/84)) ([7f3306b](https://github.com/dallay/agentsync/commit/7f3306bbb9fa64c11bbc6ea881c44230e8624eac))

## [1.14.5](https://github.com/dallay/agentsync/compare/v1.14.4...v1.14.5) (2026-01-24)

### 🐛 Bug Fixes

* **sync-optional-deps:** handle missing package.json and safely update file in place ([ad95603](https://github.com/dallay/agentsync/commit/ad95603d041f04d709876ac26006cf6b8c9e7aee))

## [1.14.4](https://github.com/dallay/agentsync/compare/v1.14.3...v1.14.4) (2026-01-24)

### 🐛 Bug Fixes

* **setup:** skip agents:sync step in CI environments ([da3e7e7](https://github.com/dallay/agentsync/commit/da3e7e7133f5a2d65311600e0ed3bd8924c229a5))

## [1.14.3](https://github.com/dallay/agentsync/compare/v1.14.2...v1.14.3) (2026-01-24)

### 🐛 Bug Fixes

* **scripts:** avoid TOCTOU by updating files via file descriptor ([#68](https://github.com/dallay/agentsync/issues/68)) ([b130af5](https://github.com/dallay/agentsync/commit/b130af516d59b7cbb06ba999f57483abea01a824))

### 📝 Documentation

* Add clean command to README usage section ([bea06cf](https://github.com/dallay/agentsync/commit/bea06cf17a65fd4bbfd449f53ecd4d18a96912f2))
* add project logo to README; update favicon with new design ([b099034](https://github.com/dallay/agentsync/commit/b099034294025020b8fe661c0cb0ae025a426c51))
* Audit and update all project documentation ([e8ba33e](https://github.com/dallay/agentsync/commit/e8ba33e8ddd8e38217a902eca0d3ab9898a6d9f3))

## [1.14.2](https://github.com/dallay/agentsync/compare/v1.14.1...v1.14.2) (2026-01-23)

### 🐛 Bug Fixes

* **config:** update site and base settings in Astro config; bump @astrojs/starlight to 0.37.4 ([60564f5](https://github.com/dallay/agentsync/commit/60564f51bb5e761452fd78e92cf7d0e0c5d2babb))
* **deps:** downgrade @astrojs/starlight to 0.37.3; update pnpm lockfile with agentsync 1.14.1 optional dependencies ([9e24dfc](https://github.com/dallay/agentsync/commit/9e24dfc230bd3f7d9d30d94c26e5d5c552f4cd7c))

## [1.14.1](https://github.com/dallay/agentsync/compare/v1.14.0...v1.14.1) (2026-01-23)

### 🐛 Bug Fixes

* **config:** update site URL to dallay.github.io/agentsync in Astro config ([13a2957](https://github.com/dallay/agentsync/commit/13a295721560a76a9487c6d217938ae717648508))

## [1.14.0](https://github.com/dallay/agentsync/compare/v1.13.0...v1.14.0) (2026-01-23)

### ✨ Features

* **ci:** update deploy-docs workflow to use --no-frozen-lockfile for pnpm install ([dbca1c6](https://github.com/dallay/agentsync/commit/dbca1c62ce56aeb4f98a689f98cd929273cfca26))

## [1.13.0](https://github.com/dallay/agentsync/compare/v1.12.0...v1.13.0) (2026-01-23)

### ✨ Features

* **ci:** update checkout action and pnpm install flags in workflows ([6381b76](https://github.com/dallay/agentsync/commit/6381b76be4ea9d068aefab00a443d782b2f937c2))

## [1.12.0](https://github.com/dallay/agentsync/compare/v1.11.0...v1.12.0) (2026-01-23)

### ✨ Features

* **deps:** release 1.x.x ([d03622c](https://github.com/dallay/agentsync/commit/d03622c42ff31c3d603ea1de964c467a15750366))

## [1.11.0](https://github.com/dallay/agentsync/compare/v1.10.0...v1.11.0) (2026-01-23)

### ✨ Features

* added documentation website ([cc2d328](https://github.com/dallay/agentsync/commit/cc2d328830c324b22a88dfecd742a32e76da42e3))

### 📝 Documentation

* add agentsync-docs workspace and npm scripts for documentation site ([d954b19](https://github.com/dallay/agentsync/commit/d954b1939f41027375f115ba7ff732c6c9846186))
* fix JSON formatting in getting started script example ([b3ce430](https://github.com/dallay/agentsync/commit/b3ce43079df04f30aae81bc0ff98eabc70d477a8))
* fix JSON formatting in getting started script example ([e855f55](https://github.com/dallay/agentsync/commit/e855f551995eed9a24d07d0f2435274735094d2b))
* update OpenCode documentation reference in agent table ([ffe5b5e](https://github.com/dallay/agentsync/commit/ffe5b5e2a8a41182dd791a203ca7121da40c0bf2))

## [1.10.0](https://github.com/dallay/agentsync/compare/v1.9.0...v1.10.0) (2026-01-22)

### ✨ Features

* Cache fs::canonicalize results to reduce I/O ([a19fe36](https://github.com/dallay/agentsync/commit/a19fe3685001d8463faf87acaf95d39308057071))

### 📝 Documentation

* add initial README with usage, configuration, and contribution guidelines ([b03390d](https://github.com/dallay/agentsync/commit/b03390dedaeaadd3b3c7755199adc70f04e11e70))

## [1.9.0](https://github.com/dallay/agentsync/compare/v1.8.3...v1.9.0) (2026-01-22)

### ✨ Features

* add OpenAI Codex CLI support ([7f3ac8c](https://github.com/dallay/agentsync/commit/7f3ac8ce31a9fdbc739735db2ed0e998907fccfe)), closes [#51](https://github.com/dallay/agentsync/issues/51)

## [1.8.3](https://github.com/dallay/agentsync/compare/v1.8.2...v1.8.3) (2026-01-22)

### 🐛 Bug Fixes

* **ci:** correct quoting and escaping for regex that verifies packaged binary executable bit ([35a957e](https://github.com/dallay/agentsync/commit/35a957ef8b290743ff25d3d8a0370b15a8a5e62c))
* **ci:** ensure agentsync binary is executable and validate before publish ([78b47dc](https://github.com/dallay/agentsync/commit/78b47dc86ce53b390a81e6f532b65281d624eb97))
* **ci:** update tar permission regex to correctly validate owner execute bit for packaged binary ([544bfa8](https://github.com/dallay/agentsync/commit/544bfa817231578cedc00c60689f78b65306dd30))

## [1.8.2](https://github.com/dallay/agentsync/compare/v1.8.1...v1.8.2) (2026-01-17)

### 🐛 Bug Fixes

* **opencode:** use standard opencode.json path and add schema validation ([fab593b](https://github.com/dallay/agentsync/commit/fab593b34d5c2c07078efc8bf84a4f23dc038168))

## [1.8.1](https://github.com/dallay/agentsync/compare/v1.8.0...v1.8.1) (2026-01-17)

### 🐛 Bug Fixes

* **docker:** remove pinned apk versions to fix build failure ([702f6c3](https://github.com/dallay/agentsync/commit/702f6c31a3ed8598afe4bd86a3783d6bb97e86c8))

## [1.8.0](https://github.com/dallay/agentsync/compare/v1.7.0...v1.8.0) (2026-01-17)

### ✨ Features

* add AgentSync configuration, AI agent symlink management, and Rust skill docs ([9c7cd87](https://github.com/dallay/agentsync/commit/9c7cd87d8f3116ae4180922ae5161b37dd070d2a))
* **docs:** improve CLI and configuration documentation ([599a39d](https://github.com/dallay/agentsync/commit/599a39d039561b269ad8b830c1e902906801c07d))
* **docs:** improve CLI and configuration documentation ([2b9f349](https://github.com/dallay/agentsync/commit/2b9f349a55b5b4582c400d198a8df0a369ef5391))

### 🐛 Bug Fixes

* **agentsync:** correct symlink destination in config and improve prepare script for cross-platform compatibility ([a9c6039](https://github.com/dallay/agentsync/commit/a9c6039b261b52800339be497cb0c32acef3a422))
* **ci:** sync pnpm-lock.yaml and migrate devDependencies to catalog ([d1079bf](https://github.com/dallay/agentsync/commit/d1079bf3f4ad09d31f97c73549e0741382a8a2c5))
* **greetings:** update action input keys to use underscores and switch to double quotes ([c99ecc9](https://github.com/dallay/agentsync/commit/c99ecc97f2b351f20181c6bd9f7daff9cb6d8af9))
* **renovate:** add schema, unify schedules, enable vulnerability alerts, and refine grouping ([99786aa](https://github.com/dallay/agentsync/commit/99786aa75bfd2604218a9be39fb0c096513729d1))
* **renovate:** remove  top-level key to satisfy Renovate config schema ([d9bd246](https://github.com/dallay/agentsync/commit/d9bd24679cade28b4eba9941f6f74ae4caac6437))
* simplify Cargo.toml version replacement and add debug logs ([178a7ca](https://github.com/dallay/agentsync/commit/178a7ca548d428d6b7bed0922c15e3fe3efe721a))

### 📝 Documentation

* Improve project documentation ([2cae016](https://github.com/dallay/agentsync/commit/2cae016de13d4a96e7551af2d994f031b7fbc771))
* use professional placeholders for branch and commit examples in README ([5718ca2](https://github.com/dallay/agentsync/commit/5718ca2aee4f573469000b91759cc5574ae91eec))

## [1.7.0](https://github.com/dallay/agentsync/compare/v1.6.0...v1.7.0) (2026-01-16)

### ✨ Features

* migrate package naming to [@dallay](https://github.com/dallay) scope and update platform dependencies ([0b9d351](https://github.com/dallay/agentsync/commit/0b9d351755664282b8a4cd67da3ddad4868985ae))

## [1.6.0](https://github.com/dallay/agentsync/compare/v1.5.0...v1.6.0) (2026-01-16)

### ✨ Features

* first release 0.1.0 ([743f490](https://github.com/dallay/agentsync/commit/743f490d2feabfcf418880f16a5737b8f40ac863))
* first release 0.1.0 ([041d51d](https://github.com/dallay/agentsync/commit/041d51d1adcfac2ed9695fddb7e45bd7a072ba03))

# Agent Sync Changelog
