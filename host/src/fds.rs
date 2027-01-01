//! Descriptors that come from the process before, on their way to the one after.
//! (Used by adb: a listener and its connections survive the switch to another app.)
use std::net::TcpListener;
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::{AsRawSocket, FromRawSocket, RawSocket};

#[cfg(unix)]
use std::os::fd::FromRawFd;
#[cfg(unix)]
pub fn raw(s: &impl AsRawFd) -> crate::os::sock::Sock { s.as_raw_fd() }
#[cfg(windows)]
pub fn raw(s: &impl AsRawSocket) -> crate::os::sock::Sock { s.as_raw_socket() as crate::os::sock::Sock }

/// A socket that came from the process before
#[cfg(unix)]
pub unsafe fn back<T: FromRawFd>(s: &str) -> Option<T> { Some(T::from_raw_fd(s.parse().ok()?)) }
#[cfg(windows)]
pub unsafe fn back<T: FromRawSocket>(s: &str) -> Option<T> { Some(T::from_raw_socket(crate::os::sock::adopt(s.parse().ok()?) as RawSocket)) }
