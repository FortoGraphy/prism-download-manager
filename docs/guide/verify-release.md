# Verify a Prism installer before running it

Keep antivirus protection enabled. If a security product quarantines the
file, leave it there. Report the detection name, version and SHA-256 if
available. Never post credentials or browser data.

For stable releases from v1.2.8 onward, use a trusted checkout of Prism,
Python 3.9+ and a recent [GitHub CLI](https://cli.github.com/) with
`gh attestation verify` and `--source-ref` support. Install the CLI outside
the checkout and Downloads folder. Authenticate with GitHub CLI beforehand.
Verification requires network access. The CLI queries GitHub using the file
digest. The script does not launch the installer.

From the repository root in PowerShell, for the Windows x64 v1.4.4 installer:

```powershell
py -3 -I scripts/verify_release.py "$HOME/Downloads/Prism_1.4.4_x64-setup.exe" v1.4.4 --commit 89d44fbfcd638de0079bbe125ba7da2e99ab1f7c --sha256 7208ae01c81daf23f399f0fad56677fb0213807ce9ba9336c087315bf1fbdfc3
```

For another release, change the file path and tag. Replace both optional
values with the full commit ID and installer digest for that release, or
omit those options. A checksum from the same download page alone cannot
prove origin.

Exit code zero means GitHub CLI verified an attestation for the file,
official repository, release workflow and requested tag. A nonzero exit
means verification did not complete successfully. Stop and investigate
before installing. A valid attestation cannot rule out malicious code,
compromised build dependencies or a compromised publisher. It does not
replace Windows Authenticode or an antivirus scan.

Run the offline tests with `python -m unittest discover -s scripts -p test_verify_release.py`.
They simulate GitHub CLI responses. See [SECURITY.md](../../SECURITY.md)
for the direct GitHub CLI procedure.
