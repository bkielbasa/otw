//! The machine's connections to servers and the drive letters mapped to
//! their shares: OTW's `netfs::Redirector`.
//!
//! One connection (one SMB session) per server, as Windows keeps one set
//! of credentials per server for a logon: a connection to a server that
//! has one with other credentials is refused with
//! ERROR_SESSION_CREDENTIAL_CONFLICT (measured: `net use` with another
//! user, or the same user with another password). A path on a server
//! OTW has no connection to logs on with the caller's own credentials.
//! Each share is connected to (TREE_CONNECT) the first time it is used.
//!
//! The requests go one at a time under the redirector's lock. A
//! connection that failed (the server went away) is made again once,
//! with the credentials it was made with.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::client::{self, Client, Logon};
use super::proto::{self, Create};
use super::error_code;
use crate::win32::inet::{ntlm, Wire};
use crate::win32::netfs::{errors, split_unc, Caller, Entry, Volume};

/// The redirector OTW registers (`dlls::Dll::redirector`).
pub struct Smb;

pub static REDIRECTOR: Smb = Smb;

/// Who a connection logged on as.
#[derive(Clone, Debug)]
struct Who {
    identity: ntlm::Identity,
    /// Named with WNetAddConnection2 (else the caller's own).
    explicit: bool,
}

/// A connection to a server.
struct Server {
    /// Its name, as first given, and in lower case.
    name: String,
    key: String,
    who: Who,
    client: Client<Box<dyn Wire>>,
    /// Its shares connected to: name in lower case, tree id, whether it
    /// is a disk.
    trees: Vec<(String, u32, bool)>,
}

/// A connection a program made: a drive letter (or none) and the share.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Use {
    local: Option<char>,
    remote: String,
}

#[derive(Default)]
struct State {
    servers: Vec<Server>,
    uses: Vec<Use>,
}

#[cfg(not(test))]
static STATE: std::sync::Mutex<Option<State>> = std::sync::Mutex::new(None);

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut state = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(state.get_or_insert_with(State::default))
}

#[cfg(test)]
std::thread_local! {
    /// Each test's own machine.
    static STATE: core::cell::RefCell<State> = core::cell::RefCell::new(State::default());
    /// How a test's redirector reaches a server (its in-process one).
    static CONNECT: core::cell::RefCell<Option<Box<dyn Fn(&str) -> Result<Box<dyn Wire>, u32>>>> = core::cell::RefCell::new(None);
}

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

/// Make this thread's connections reach servers through `connect` (the
/// tests' servers), with no connections yet.
#[cfg(test)]
pub fn connect_for_tests(connect: impl Fn(&str) -> Result<Box<dyn Wire>, u32> + 'static) {
    CONNECT.with(|c| *c.borrow_mut() = Some(Box::new(connect)));
    STATE.with(|s| *s.borrow_mut() = State::default());
}

/// A new connection to `server`'s port 445.
fn wire_to(server: &str) -> Result<Box<dyn Wire>, u32> {
    #[cfg(test)]
    if let Some(wire) = CONNECT.with(|c| c.borrow().as_ref().map(|connect| connect(server))) {
        return wire;
    }
    tcp(server)
}

fn tcp(server: &str) -> Result<Box<dyn Wire>, u32> {
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
    let ip = if server.eq_ignore_ascii_case("localhost") {
        Ipv4Addr::LOCALHOST
    } else if let Ok(ip) = server.parse::<Ipv4Addr>() {
        ip
    } else {
        *crate::win32::netcfg::resolver::resolve(server).first().ok_or(errors::BAD_NETPATH)?
    };
    let stream = TcpStream::connect_timeout(&SocketAddr::V4(SocketAddrV4::new(ip, 445)), core::time::Duration::from_secs(20)).map_err(|_| errors::BAD_NETPATH)?;
    let _ = stream.set_nodelay(true);
    let mut wire = crate::win32::inet::client::Tcp(stream);
    wire.set_timeout(Some(core::time::Duration::from_secs(60)));
    Ok(Box::new(wire))
}

/// A connection to `server` logged on as `who`.
fn connect(server: &str, who: &Who, caller: &Caller) -> Result<Client<Box<dyn Wire>>, u32> {
    let wire = wire_to(server)?;
    let mut guid = [0u8; 16];
    crate::win32::nt::fill_random(&mut guid, 0x534d);
    let mut client = Client::negotiate(wire, &proto::DIALECTS, &guid).map_err(error_code)?;
    let mut context = ntlm::context_for(server, &caller.computer);
    context.target_name = format!("cifs/{server}");
    client.session_setup(&Logon { identity: who.identity.clone(), context }).map_err(error_code)?;
    Ok(client)
}

/// Who connects when the caller names nobody: the caller.
fn caller_who(caller: &Caller) -> Result<Who, u32> {
    let credentials = caller.credentials.as_ref().ok_or(errors::LOGON_FAILURE)?;
    Ok(Who { identity: ntlm::Identity { user: credentials.user.clone(), domain: credentials.domain.clone(), nt_hash: credentials.nt_hash }, explicit: false })
}

impl State {
    /// The connection to `server`, made (as the caller) if there is none.
    fn server(&mut self, server: &str, caller: &Caller) -> Result<usize, u32> {
        let key = server.to_lowercase();
        if let Some(index) = self.servers.iter().position(|s| s.key == key) {
            return Ok(index);
        }
        let who = caller_who(caller)?;
        let client = connect(server, &who, caller)?;
        self.servers.push(Server { name: server.to_string(), key, who, client, trees: Vec::new() });
        Ok(self.servers.len() - 1)
    }

    /// Run `f` on `share` of `server`'s connection; once more on a new
    /// connection if this one failed.
    fn on_share<R>(&mut self, caller: &Caller, server: &str, share: &str, mut f: impl FnMut(&mut Client<Box<dyn Wire>>, u32) -> client::Result<R>) -> Result<R, u32> {
        for attempt in 0..2 {
            let index = self.server(server, caller)?;
            let entry = &mut self.servers[index];
            let share_key = share.to_lowercase();
            let tree = match entry.trees.iter().find(|(name, ..)| *name == share_key) {
                Some(&(_, tree, disk)) => Ok((tree, disk)),
                None => entry.client.tree_connect(&format!("\\\\{}\\{share}", entry.name)).map(|(tree, kind)| {
                    let disk = kind == proto::SHARE_DISK;
                    entry.trees.push((share_key.clone(), tree, disk));
                    (tree, disk)
                }),
            };
            let result = match tree {
                Ok((_, false)) => return Err(errors::NOT_SUPPORTED),
                Ok((tree, true)) => f(&mut entry.client, tree),
                Err(error) => Err(error),
            };
            match result {
                Err(client::Error::Wire(_)) | Err(client::Error::Status(proto::status::NETWORK_NAME_DELETED | proto::status::USER_SESSION_DELETED)) if attempt == 0 => {
                    // The connection is gone: made again, as it was made.
                    let old = self.servers.remove(index);
                    match connect(&old.name, &old.who, caller) {
                        Ok(client) => self.servers.push(Server { trees: Vec::new(), client, ..old }),
                        Err(code) => return Err(code),
                    }
                }
                other => return other.map_err(error_code),
            }
        }
        Err(errors::UNEXP_NET_ERR)
    }
}

/// A path's server, share and the path below the share.
fn parts(path: &str) -> Result<(String, String, String), u32> {
    let (share, rest) = split_unc(path).ok_or(errors::BAD_NETPATH)?;
    let mut names = share[2..].splitn(2, '\\');
    let server = names.next().unwrap_or_default().to_string();
    let share = names.next().unwrap_or_default().to_string();
    Ok((server, share, rest))
}

fn entry(name: &str, short: &str, info: &proto::FileInfo) -> Entry {
    Entry { name: name.to_string(), short: short.to_string(), attributes: info.attributes, size: info.size, created: info.created, accessed: info.accessed, written: info.written }
}

/// Open `name`, run `f` on it, close it (whatever `f` did).
fn opened<R>(client: &mut Client<Box<dyn Wire>>, tree: u32, name: &str, create: &Create, f: impl FnOnce(&mut Client<Box<dyn Wire>>, &proto::Opened) -> client::Result<R>) -> client::Result<R> {
    let open = client.create(tree, name, create)?;
    let result = f(client, &open);
    let closed = client.close(tree, &open.file_id);
    let value = result?;
    closed?;
    Ok(value)
}

fn open_for(access: u32, disposition: u32, options: u32) -> Create {
    Create { access: access | proto::SYNCHRONIZE, attributes: 0, share: proto::SHARE_ALL, disposition, options }
}

impl crate::win32::netfs::Redirector for Smb {
    fn add_connection(&self, caller: &Caller, local: Option<char>, remote: &str, user: Option<&str>, password: Option<&str>) -> Result<(), u32> {
        let (server, share, _) = parts(remote).map_err(|_| errors::BAD_NET_NAME)?;
        let remote = remote.trim_end_matches('\\').to_string();
        let local = local.map(|l| l.to_ascii_uppercase());
        with(|state| {
            if let Some(letter) = local {
                let local_drive = letter == 'C' || crate::win32::crt::drive_letter_root(letter as u8).is_some();
                if local_drive || state.uses.iter().any(|u| u.local == Some(letter)) {
                    return Err(errors::ALREADY_ASSIGNED);
                }
            }
            let key = server.to_lowercase();
            let named = user.map(|user| Who { identity: ntlm::Identity::new(user, password.unwrap_or(""), &caller.computer), explicit: true });
            match (state.servers.iter().position(|s| s.key == key), &named) {
                // Another user, or another password: one set of
                // credentials a server (measured).
                (Some(index), Some(who)) => {
                    let had = &state.servers[index].who.identity;
                    if !had.user.eq_ignore_ascii_case(&who.identity.user) || had.nt_hash != who.identity.nt_hash {
                        return Err(errors::SESSION_CREDENTIAL_CONFLICT);
                    }
                }
                (Some(_), None) => {}
                (None, named) => {
                    let who = match named {
                        Some(who) => who.clone(),
                        None => caller_who(caller)?,
                    };
                    let client = connect(&server, &who, caller).map_err(|code| if code == errors::BAD_NETPATH { errors::BAD_NET_NAME } else { code })?;
                    state.servers.push(Server { name: server.clone(), key, who, client, trees: Vec::new() });
                }
            }
            // The share must be there (ERROR_BAD_NET_NAME).
            state.on_share(caller, &server, &share, |_, _| Ok(())).map_err(|code| if code == errors::BAD_NETPATH { errors::BAD_NET_NAME } else { code })?;
            state.uses.push(Use { local, remote });
            Ok(())
        })
    }

    fn cancel_connection(&self, name: &str, force: bool) -> Result<(), u32> {
        let name = name.trim_end_matches('\\');
        with(|state| {
            let bytes = name.as_bytes();
            let index = if bytes.len() == 2 && bytes[1] == b':' {
                let letter = (bytes[0] as char).to_ascii_uppercase();
                state.uses.iter().position(|u| u.local == Some(letter))
            } else {
                state.uses.iter().position(|u| u.local.is_none() && u.remote.eq_ignore_ascii_case(name))
            };
            let index = index.ok_or(errors::NOT_CONNECTED)?;
            // Not while a file is open on it, unless forced (measured).
            if !force && crate::win32::netfs::files_open_under(&state.uses[index].remote) {
                return Err(errors::OPEN_FILES);
            }
            let gone = state.uses.remove(index);
            // A server no use is left of, whose connection a program
            // named the credentials of, is let go of: its credentials go
            // with it.
            if let Ok((server, ..)) = parts(&gone.remote) {
                let key = server.to_lowercase();
                let used = state.uses.iter().any(|u| parts(&u.remote).is_ok_and(|(s, ..)| s.eq_ignore_ascii_case(&key)));
                if !used {
                    if let Some(index) = state.servers.iter().position(|s| s.key == key && s.who.explicit) {
                        let mut server = state.servers.remove(index);
                        let _ = server.client.logoff();
                    }
                }
            }
            Ok(())
        })
    }

    fn connection_of(&self, letter: char) -> Option<String> {
        let letter = letter.to_ascii_uppercase();
        with(|state| state.uses.iter().find(|u| u.local == Some(letter)).map(|u| u.remote.clone()))
    }

    fn connections(&self) -> Vec<(Option<char>, String)> {
        with(|state| state.uses.iter().map(|u| (u.local, u.remote.clone())).collect())
    }

    fn info(&self, caller: &Caller, path: &str) -> Result<Entry, u32> {
        let (server, share, rest) = parts(path)?;
        let name = rest.rsplit('\\').next().unwrap_or("").to_string();
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                let open = client.create(tree, &rest, &open_for(proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, 0))?;
                let _ = client.close(tree, &open.file_id);
                Ok(entry(&name, "", &open.info))
            })
        })
    }

    fn list(&self, caller: &Caller, path: &str) -> Result<Vec<Entry>, u32> {
        let (server, share, rest) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::FILE_READ_DATA | proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, proto::FILE_DIRECTORY_FILE), |client, open| {
                    Ok(client.list(tree, &open.file_id, "*")?.iter().map(|e| entry(&e.name, &e.short, &e.info)).collect())
                })
            })
        })
    }

    fn read(&self, caller: &Caller, path: &str) -> Result<Vec<u8>, u32> {
        let (server, share, rest) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::GENERIC_READ, proto::FILE_OPEN, proto::FILE_NON_DIRECTORY_FILE), |client, open| client.read_all(tree, &open.file_id))
            })
        })
    }

    fn write(&self, caller: &Caller, path: &str, data: &[u8]) -> Result<(), u32> {
        let (server, share, rest) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::GENERIC_WRITE | proto::GENERIC_READ, proto::FILE_OVERWRITE_IF, proto::FILE_NON_DIRECTORY_FILE), |client, open| {
                    client.write(tree, &open.file_id, 0, data)
                })
            })
        })
    }

    fn create_dir(&self, caller: &Caller, path: &str) -> Result<(), u32> {
        let (server, share, rest) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                let open = client.create(tree, &rest, &open_for(proto::FILE_READ_ATTRIBUTES, proto::FILE_CREATE, proto::FILE_DIRECTORY_FILE))?;
                client.close(tree, &open.file_id)
            })
        })
    }

    fn remove(&self, caller: &Caller, path: &str, directory: bool) -> Result<(), u32> {
        let (server, share, rest) = parts(path)?;
        let options = if directory { proto::FILE_DIRECTORY_FILE } else { proto::FILE_NON_DIRECTORY_FILE };
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::DELETE | proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, options), |client, open| {
                    client.set_info(tree, &open.file_id, proto::FILE_DISPOSITION_INFORMATION, &[1])
                })
            })
        })
    }

    fn rename(&self, caller: &Caller, from: &str, to: &str, replace: bool) -> Result<(), u32> {
        let (server, share, rest) = parts(from)?;
        let (_, _, target) = parts(to)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::DELETE | proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, 0), |client, open| {
                    client.set_info(tree, &open.file_id, proto::FILE_RENAME_INFORMATION, &proto::rename_information(&target, replace))
                })
            })
        })
    }

    fn set_attributes(&self, caller: &Caller, path: &str, attributes: u32) -> Result<(), u32> {
        let (server, share, rest) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, &rest, &open_for(proto::FILE_WRITE_ATTRIBUTES | proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, 0), |client, open| {
                    client.set_info(tree, &open.file_id, proto::FILE_BASIC_INFORMATION, &proto::basic_information_attributes(attributes))
                })
            })
        })
    }

    fn volume(&self, caller: &Caller, path: &str) -> Result<Volume, u32> {
        let (server, share, _) = parts(path)?;
        with(|state| {
            state.on_share(caller, &server, &share, |client, tree| {
                opened(client, tree, "", &open_for(proto::FILE_READ_ATTRIBUTES, proto::FILE_OPEN, proto::FILE_DIRECTORY_FILE), |client, open| {
                    let mut volume = proto::Volume::default();
                    let id = open.file_id;
                    volume.read_volume(&client.query_info(tree, &id, proto::INFO_FILESYSTEM, proto::FS_VOLUME_INFORMATION)?).ok_or(client::Error::Protocol)?;
                    volume.read_size(&client.query_info(tree, &id, proto::INFO_FILESYSTEM, proto::FS_SIZE_INFORMATION)?).ok_or(client::Error::Protocol)?;
                    volume.read_attributes(&client.query_info(tree, &id, proto::INFO_FILESYSTEM, proto::FS_ATTRIBUTE_INFORMATION)?).ok_or(client::Error::Protocol)?;
                    Ok(volume)
                })
            })
        })
        .map(|v| Volume {
            total_bytes: v.total_units * v.unit_bytes(),
            free_bytes: v.free_units * v.unit_bytes(),
            sectors_per_cluster: v.sectors_per_unit,
            bytes_per_sector: v.bytes_per_sector,
            label: v.label,
            serial: v.serial,
            file_system: v.file_system,
            flags: v.flags,
            max_component: v.max_component,
        })
    }
}
