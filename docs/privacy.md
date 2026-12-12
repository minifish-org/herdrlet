# herdrlet privacy policy

This policy covers herdrlet for iPhone and iPad, an independent client for Herdr Core. You use your SSH account on a machine you choose.

## SSH connections

herdrlet connects directly to the SSH hosts you configure. It uses your SSH username and device public key to authenticate. The encrypted SSH connection carries Herdr Core requests, including terminal input you send and output you view. Your host and the software running there may retain connection logs, terminal history, or other session data under the host operator's policies. Check with your host operator about access to or deletion of that data.

iOS and iPadOS may ask for local network access. herdrlet uses that access to reach SSH hosts on your local network. You can manage the permission in Settings.

## Data on your device

The app stores saved SSH addresses and your last selected host in its app storage to reconnect when you reopen it. It generates a device SSH key for authentication. The private key and confirmed host fingerprints are stored in the device's Keychain, with iCloud Keychain sync disabled for those items. You can copy the public key to authorize the device on an SSH host.

The herdrlet project receives no SSH credentials or terminal data from the app. herdrlet includes no ads, tracking, analytics, or crash-reporting services. If you choose to share diagnostics with Apple, Apple may make usage and crash reports available through App Store Connect. [Apple's analytics privacy information](https://developer.apple.com/help/app-store-connect-analytics/overview/analytics-reports-api/)

## Removing a connection

Touch and hold a machine's name in the machine list and confirm **Forget** to remove its saved address. The SSH key and trusted fingerprint remain in the device's Keychain. To revoke the device's access, remove its public key from the SSH account on the host.

## Contact

For privacy questions, contact the project through GitHub. Keep SSH addresses, credentials, and private terminal output out of public posts. [herdrlet issue tracker](https://github.com/minifish-org/herdrlet/issues)
