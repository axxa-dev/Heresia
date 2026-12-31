//! Heresia as an application of Android. There a program is one process with one window, so the owner of the samples runs
//! in it, on a thread beside the window, and they speak over the same messages as elsewhere. Nothing is here on other
//! systems.
#[cfg(target_os = "android")]
mod activity;
#[cfg(target_os = "android")]
mod application;
