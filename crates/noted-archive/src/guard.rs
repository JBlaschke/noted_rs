//! The address rules of the archiver (§8 step 1): which addresses a fetch may reach.

use std::net::IpAddr;

use url::Url;

use crate::ArchiveError;

/// Whether an address is public: not loopback, private, link-local, unique-local,
/// unspecified, multicast or another special range (IPv4-mapped IPv6 addresses are judged
/// by the IPv4 address inside).
pub fn is_public(addr: IpAddr) -> bool {
    todo!()
}

/// Checks the addresses a URL's host resolved to. Unless `allow_private`, a single address
/// that is not public refuses the URL with `ArchiveError::Forbidden`.
pub fn check(url: &Url, addrs: &[IpAddr], allow_private: bool) -> Result<(), ArchiveError> {
    todo!()
}
