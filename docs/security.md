# Security

This page describes how Carapace stores secrets, verifies servers and protects key files. To report a vulnerability, see [SECURITY.md](../SECURITY.md).

## Secrets and the system keychain

Passwords, passphrases and secret variable values are stored only in the operating system's keychain, under the service name `org.tbounsiar.carapace`:

| OS | Keychain |
| - | - |
| Windows | Credential Manager (Windows Credentials) |
| macOS | Keychain (your default keychain, usually the login keychain) |
| Linux | Secret Service API: GNOME Keyring, KWallet or another provider, which must be running and unlocked |

Three kinds of entries are stored:

- **Secret variable values**, global or per project.
- **Saved connection secrets**: a password or passphrase you typed when connecting with **Remember in the system keychain** ticked. It is saved only after the server accepted it, and it is tied to the host's resolved `user@hostname:port` and jump hosts (password) or key path (passphrase). If those change, the entry is not used and is deleted.
- **Remembered key passphrases**, set on the SSH keys page. One is used only for a key file whose fingerprint matches the registered key, so a different file placed at the same path never receives it.

A secret is never written to `data.json` or `settings.toml`, to logs or to error messages, The interface only learns whether a value is set. It reads a secret variable's value only when you press the eye next to it, and clears it from the field when you hide it again unchanged. Error messages may name a variable, never its value.

Secrets are removed from the keychain when you delete the host, project, variable or key they belong to, when you use **Forget saved password** / **Forget passphrase**, and when a host moves to another scope. A saved secret the server refuses is deleted. When the server does not say clearly that the password was wrong, it is kept, see [Questions of the server](#questions-of-the-server). A password typed for **Test connection** is never stored.

Plain variables cannot be used in password or passphrase fields, and secret variables cannot be used in hostname, port, username or key path fields, which are displayed and logged.

## Questions of the server

With keyboard-interactive authentication, the server writes the questions. They are asked only after the host key is verified, and the dialog names the host asking.

- The text of the server is shown as plain text, without control, invisible or text direction characters, and long texts are cut. A server that asks more than 8 questions at once, or more than 20 times, is refused.
- Your answers are sent to that server only. They are not logged or saved, and the fields are cleared when you submit.
- The host's password answers a question on its own only if the host is set to password authentication, the server has not already accepted or refused it, and the only question asks for a password, in a field that hides the answer. The question has to be the word "password", in one of about twenty languages, with nothing more than your user name, the host or words such as "Enter your". Any other word, as in "One-time password" or "VPN password", leaves the question to you, and so does any other text sent by the server. It does so once per connection.
- A saved password refused as the answer to such a question is deleted from the system keychain, like one refused by the password method. If you answered other questions in the same try, or something else came after the password, such as an approval on your phone, the server does not say what was wrong: the password is kept, and deleted only if you then sign in with another one.
- A saved password that was sent without a clear answer, for example because the server closed the connection, is not sent again: Carapace tells you so and asks you for the password until a connection succeeds with the saved one, or until it is restarted. This avoids locking the account with a wrong password. If you close a later question, such as the one for a code, the saved password stays in use: the server refused nothing.

The server can ask anything in this dialog. Do not type the password of another service in it.

## Host key verification

Every connection checks the server's host key. There is no option to turn this off.

Carapace looks the host up in its own `known_hosts` file (in the data folder) first, then in your `~/.ssh/known_hosts`, which it reads but never writes. Plain and hashed (`|1|…`) entries are supported, on `host` or `[host]:port`. Keys listed under `@revoked` are refused.

- **Unknown host**: Carapace shows the host, the key algorithm and the SHA256 fingerprint and waits for your decision (up to two minutes). **Accept and connect** adds the key to Carapace's `known_hosts`; **Reject** or no answer stops the connection.
- **Changed key**: if the host has a known key and the server presents a different one, the connection is refused and **Host key has changed** shows the known and presented fingerprints. This happens when a server is reinstalled or its keys are rotated, and also when someone intercepts the connection. Check the new fingerprint with the server administrator before choosing **Replace stored key**, which stores the new key and connects. **Close** leaves everything as it was.
- If a `known_hosts` file cannot be read (permissions, a folder in its place), the connection fails instead of treating the host as unknown.

![Host key has changed](images/host-key-changed-light.png)

Limitation: the host key is checked on the first key exchange of a connection only. A different key presented on a later rekey is not detected.

## Jump hosts

A host reached through [jump hosts](jump-hosts.md) gets its own SSH connection from this computer, carried by the jump host's connection. Its host key is checked like any other, and its credentials are never given to the jump host. No SSH agent is forwarded. A route that is missing a host, loops or is too long is refused; it never falls back to a direct connection.

## Key files

- Private keys generated by Carapace are created readable and writable by you only: mode `600` on macOS and Linux, an access list granting only your account on Windows. The default `keys/` folder is owner-only too.
- Existing files are never overwritten when generating.
- The SSH keys page shows a warning when a key file can be read by other users.
- Carapace reads key files only from local drives; paths to network shares are refused.
- Deleting key files is only possible for keys Carapace generated, and only if the files still hold that key.

## Files you edit

Copies of files opened in an [external editor](external-editor.md) are stored in owner-only folders in the data folder and deleted when you stop editing. Before each upload Carapace checks that the host still presents the host key and address it had when the file was opened, so a save is never sent to a different server.

## System terminal

**New system terminal** starts your installed `ssh` client in the operating system's terminal (see [Getting started](getting-started.md#open-a-host-in-your-system-terminal)). Carapace gives it only the user, hostname, port and key file path: no password, passphrase or token, on the command line or in the environment, and no option that changes host key checking. That `ssh` authenticates by itself and checks your `~/.ssh/known_hosts`. Host fields are validated and passed as separate arguments, never as a shell command line; on Linux and macOS, values holding spaces or shell characters are refused.

## HTTP requests

A request stores `${name}` references, never secret values. Secret variables are resolved in the backend when the request is sent, and the interface only ever sees `••••••` in their place, in what was sent and in the response. A secret cannot be used in the URL's host or path, which end up in server and proxy logs. On a redirect to another origin, `Authorization`, `Cookie`, `Proxy-Authorization` and headers that used a secret are dropped.

HTTPS certificates are verified against the operating system's trust store, with no option to bypass it. Responses stay in memory and are not logged; the log records nothing about a request. **Save body…** writes the body as received, so a secret value the server echoed back is in the saved file. See [HTTP requests](http-requests.md).

## What Carapace never stores or sends

- Passwords and passphrases anywhere outside the keychain.
- Private keys outside the file you chose or generated; keys are not copied on import.
- Your servers, credentials or files to any third party. Carapace has no account and no server; connections go directly from your computer to your hosts.

Anonymous usage data, on by default and shown before anything is sent at first launch, can be turned off category by category; it is described in [PRIVACY.md](../PRIVACY.md).
