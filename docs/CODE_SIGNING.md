# Code signing

## Code signing policy

**Status:** Windows builds are **not signed yet**. This project is preparing to use free code
signing for open-source projects provided by [SignPath.io](https://signpath.io), with the
certificate issued by the [SignPath Foundation](https://signpath.org). Once the application is
accepted, this section is updated and every Windows release is signed.

How signing will work:

- Only binaries built from this repository's source by the automated GitHub Actions workflow
  (`.github/workflows/build.yml`, GitHub-hosted runners) are submitted for signing. Nothing is
  built or signed on a developer's machine.
- The application executable and the Windows installer (the NSIS `setup.exe`) are signed.
  Signed releases ship only that installer, not the `.msi`: the packaging tool edits the app
  executable in place with the installer type, and the MSI needs a different edit, which would
  invalidate the signature. The bundled ffmpeg is an unmodified upstream build that is not ours
  to sign; it is included as shipped (see `THIRD_PARTY_NOTICES.md`).
- Every release is approved by hand in SignPath before it is signed.

Team roles (everyone with these roles uses multi-factor authentication on GitHub and SignPath):

| Role | Who |
|---|---|
| Authors (may change the source without review) | [SabrSMD](https://github.com/SabrSMD) |
| Reviewers (review changes from anyone else) | [SabrSMD](https://github.com/SabrSMD) |
| Approvers (approve each signing request) | [SabrSMD](https://github.com/SabrSMD) |

## Privacy policy

This program does not send your audio, transcripts or any usage information anywhere. It
contacts other systems only when you ask it to:

- the first time you transcribe in a language, it downloads that language's speech model from
  Hugging Face;
- when you use "Get audio from a link", it downloads the yt-dlp tool from GitHub (once) and
  fetches the page you entered, which also reveals your address to that site;
- release builds are produced on GitHub, not on your computer.

There is no analytics, telemetry or automatic update check. Third-party components keep their
own policies (Hugging Face, GitHub, and the sites you paste links from).

## Setting up signing (one-time, by the project owner)

Signing needs steps only the project owner can do. The workflow is already written and stays
off until step 5.

1. **Check eligibility** at <https://signpath.org/terms>: the project needs an OSI-approved
   license (this one is MIT), must have been released in the form to be signed, and must build
   from source on GitHub-hosted runners. At the time this was written the page did not say the
   repository had to be public, but SignPath reviews the source, so make the repository public
   (GitHub: Settings > General > Danger Zone > Change visibility) before applying.
2. **Apply** through the Apply page on signpath.org. Link the repository and this document as
   the code signing policy, and expect a discretionary review.
3. **In SignPath**, once accepted:
   - add the predefined **GitHub.com** trusted build system and link it to the project;
   - create two artifact configurations by pasting the files in `.signpath/`:
     slug `app-exe` (`artifact-configuration-app-exe.xml`) and slug `installer`
     (`artifact-configuration-installer.xml`);
   - create a signing policy (the workflow assumes the slug `release-signing`) that requires
     manual approval;
   - create an API token for a user that may submit to that project and policy.
4. **In GitHub** (Settings > Secrets and variables > Actions):
   - secret `SIGNPATH_API_TOKEN`: the token from step 3;
   - variable `SIGNPATH_ORGANIZATION_ID`: your SignPath organization ID;
   - optional variables `SIGNPATH_PROJECT_SLUG` (default `transcriber`) and
     `SIGNPATH_SIGNING_POLICY_SLUG` (default `release-signing`).
5. **Switch it on**: signing starts automatically on the next Windows build once
   `SIGNPATH_ORGANIZATION_ID` is set. Start the workflow by hand (Actions > Build > Run
   workflow), approve the two requests in SignPath, and check the installer's digital
   signature (right-click > Properties > Digital Signatures). The workflow itself fails the
   build if the app's or the installer's signature is not valid after packaging.
6. **Update this page** (the status line above) and mention signing in the README.

The workflow signs twice on purpose: first the application executable, then the installer
that contains it. Windows Smart App Control judges every executable, so signing only the
installer would leave the installed program unsigned. Packaging runs twice as well: once to
apply the packaging tool's in-place edit to the app (which is then signed), and once more
around the signed app (re-applying the same edit changes nothing, so the signature stays valid).

## Windows Smart App Control

Smart App Control (Windows 11) blocks unsigned programs it has no reputation for. A signed
build is expected to pass, but that has not been tested yet; the first signed release is the
test. The bundled ffmpeg stays unsigned, so if Windows refuses to run it the app cannot read
audio files; in that case install ffmpeg yourself and put it on the PATH (the app falls back to
it), and tell the maintainer.
