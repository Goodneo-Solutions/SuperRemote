# 0.1.6

## Security

- **Post-quantum identities**: servers and devices now prove who they are with ML-DSA-65 beside Ed25519. An app or a page that holds the pin of its server's key takes that server only with its ML-DSA-65 signature, and a device whose key the server holds must sign with it.
- **Relay tickets**: a device that belongs to nobody is relayed only for a controller that shows a ticket of the server's sign-in provider. The ticket lets that one controller through and nobody else.

## Browser

- **Devices on RustDesk's network**: the browser library reaches devices on RustDesk's public network, with the RustDesk account sign-in made in the page. Such sessions use RustDesk's key exchange and are reported as not post-quantum.
- **Connect with ID and password**: the browser library opens a device with its ID and password. A wrong password is asked for again on the same connection.
- **Verified sessions**: a session reports when both the server and the device proved their post-quantum identity keys.
- **Clear refusal**: a browser that may not be relayed to a device is told so at once.

## Server

- **Devices that allow their password**: a device whose owner allows access with ID and password is found and relayed without a session grant.
- **Password switch**: a device registers again as soon as its owner turns access with ID and password on or off.

# 0.1.5

- First release of the app: Android, iPhone, macOS, Windows (x64, ARM64) and Linux (x64, ARM64).
