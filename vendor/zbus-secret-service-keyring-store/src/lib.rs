/*!

# zbus-secret-service credential store for keyring

This module implements a credential store for the
[keyring](https://github.com/open-source-cooperative/keyring-rs/wiki/Keyring)
that uses the secret service as its back end via the
[zbus-secret-service crate](https://crates.io/crates/zbus-secret-service).

## Attributes

Credentials in the Secret Service are called _items_. Items are organized into
groups called _collections_. Items are found by searching on their attributes
(key-value pairs). Each item has a unique ID called a _path_ but the path is not
visible to clients and cannot be used to find an item.

This store, by default, creates items in the _default_ collection (aka the
user's login collection). Specifying a `target` modifier when creating an entry
will create a new collection named by the target and the item for the entry will
be created in that collection.

This implementation controls the following attributes on items:

- `service` (required & taken from the `service` parameter to the entry creation call)
- `username` (required & taken from the `user` parameter to the entry creation call)
- `target` (optional & taken from the `target` modifier in the entry creation call)

In addition, when creating a new item, this implementation assigns
the created item a `label` property (for use in Secret Service UI). If the
modifier `label` is set in the entry creation call, that value is used
as the label. Otherwise, the label is set to the Rust-formatted string:
`keyring:{user}@{service}`.

Client code is allowed to retrieve and to set all attributes _except_ the
three that are controlled by this implementation. The attributes also include
`keyring:content-type`, the content type of the item's secret; see
[Content types](#content-types). The label is accessible and settable via
credential-level calls, but not via entry-level calls.
The example program in this crate shows how to get at the credential object
in an entry and use its API.

## Ambiguity

Existing items are always searched for at the service level, which means all
collections are searched. The search attributes used are `service` (set from the
entry service) and `username` (set from the entry user). In addition, if a
`target` modifier was specified in the creation call of an entry, the `target`
attribute is also used in the search for that entry: this allows items with the
same service and user in different collections to be distinguished.

Note that existing items created or updated by 3rd party applications may have
additional attributes; such items will be found when searching for items with
the same service and user.

## Features

This crate has no features of its own: all of its features are simply passed
on to the [secret-service crate](https://crates.io/crates/secret-service)
that it uses to communicate with Secret Service. (See the
[docs for that crate](https://docs.rs/secret-service) for details.)
You must enable one of the two cryptography features, `crypto-rust` or
`crypto-openssl`. The runtime features `rt-default` (on by default) and
`rt-tokio` map to the `default-rt` and `tokio` features of `zbus`; you only
need `rt-tokio` if you want this crate's blocking calls to run on your
existing `tokio` executor.

## Headless usage

If you must use the secret-service on a headless linux box, be aware that there
are known issues with getting zbus and secret-service and the gnome keyring to
work properly in headless environments. For a quick workaround, look at how this
project's
[CI workflow](https://github.com/hwchen/keyring-rs/blob/master/.github/workflows/ci.yaml)
starts the Gnome keyring unlocked with a known password; a similar solution is
also documented in the
[Python Keyring docs](https://pypi.org/project/keyring/)
(search for "Using Keyring on headless Linux systems"). The following `bash`
function may be helpful:

```shell
function unlock-keyring ()
{
    read -rsp "Password: " pass
    echo -n "$pass" | gnome-keyring-daemon --unlock
    unset pass
}
```

For an excellent treatment of all the headless zbus issues, see
[this answer on ServerFault](https://serverfault.com/a/906224/79617).

## Usage on Windows Subsystem for Linux

As noted in
[this issue on GitHub](https://github.com/open-source-cooperative/keyring-rs/issues/133),
there is no "default" collection defined under WSL.  So this crate will not work
on WSL unless you specify a non-`default` target modifier on every specifier.

## Content types

Every secret in the Secret Service carries a content type (a MIME type), and
some implementations go by it. KeePassXC only puts a secret whose content type
is (or derives from) `text/plain` in an entry's password field, and keeps
others as an attachment. The KDE Wallet only stores secrets with a `text/`
content type as password entries, and others as binary entries. (See
[issue #25](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/issues/25).)

So this store sets the content type by what is being stored: passwords
(`set_password`) as `text/plain`, secrets (`set_secret`) as
`application/octet-stream`. Store a credential as a password if it's text, and
users will see it as one.

An entry can use other content types, given by modifiers in the entry creation
call: `password-content-type` for its passwords and `secret-content-type` for
its secrets. Use them to describe the secret, e.g. `image/jpeg` for an image.

Each item stores a content type along with its secret. The content type of an
item is accessible as its `keyring:content-type` attribute. (The `keyring:`
prefix is used to avoid conflicts with the names of existing attributes.)
Updating the `keyring:content-type` attribute updates the content type on the
item.

Wrappers (the credentials returned by searches and by `get_credential`) wrap
existing items, which already have content types. Unlike specifiers, setting a
password or secret on a wrapper does _not_ set the item's content type. You can
update the wrapper's `keyring:content-type` attribute if you need to do that.

Secret Service implementations needn't accept every content type: oo7, for
one, rejects those it doesn't treat as text or binary data. Leave out
parameters such as `charset`: oo7 before 0.7 rejects them too, and libsecret
doesn't read a password whose content type has them. GNOME Keyring doesn't keep
content types at all: it reports `text/plain` for every secret.

## Usage with KDE Wallet

On many KDE-based desktop systems, the default Secret Service implementation
is provided by the KDE Wallet (and its included secret-service-api wrapper).
Since the KDE Wallet itself is limited to reading and writing UTF-8 data,
you cannot use this module to store arbitrary binary secrets unless you
first encode them as UTF-8 strings (e.g., via base64 encoding). Once you
encode your secrets in UTF-8, you can read and write them as either
passwords or secrets in this interface. Set them as passwords if you want the
KDE Wallet to show them as passwords: as secrets, they are stored as binary
entries (see [Content types](#content-types)).

*/

/// Credentials for Secret Service entries.
pub mod cred;
pub mod errors;
mod service;
/// The credential store backed by the Secret Service.
pub mod store;
pub use store::Store;
#[cfg(test)]
mod tests;
