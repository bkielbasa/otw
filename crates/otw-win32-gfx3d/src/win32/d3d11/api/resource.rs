//! What every device child answers: its DXGI side (share handles, the keyed mutex), the device's multithread lock and the ID3D11DeviceChild methods.

use super::*;

/// D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX
pub(super) const MISC_SHARED_KEYEDMUTEX: u32 = 0x100;
/// D3D11_RESOURCE_MISC_RESTRICT_SHARED_RESOURCE
const MISC_RESTRICT_SHARED_RESOURCE: u32 = 0x2000;

/// A buffer's or texture's MiscFlags, from its description as given.
pub(super) fn misc_flags(kind: Kind, desc: &[u8]) -> u32 {
    let at = match kind {
        Kind::Buffer => 16,
        Kind::Texture1D => 28,
        Kind::Texture2D => 40,
        Kind::Texture3D => 32,
        _ => return 0,
    };
    if desc.len() < at + 4 {
        return 0;
    }
    le32(desc, at)
}

/// IDXGIKeyedMutex's methods. Every device draws at once, on the thread
/// that calls it, and one process's devices share their resources, so the
/// lock is always free: AcquireSync gets it whatever key it is given.
pub(super) fn keyed_mutex(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole (a 64-bit program's may be above 4 GiB, #2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        // (iid, &object): the device, as IDXGIDevice or ID3D11Device.
        "GetDevice" | "GetParent" => {
            let resource = match object(ctx, p(0)) { Some(Object::KeyedMutex { resource }) => resource, _ => 0 };
            let device = owner(ctx, resource);
            match device {
                Some(device) => query_at(ctx, memory, device, w(1), w(2)),
                None => {
                    put_ptr_at(memory, w(2), 0);
                    E_NOINTERFACE
                }
            }
        }
        "AcquireSync" | "ReleaseSync" => S_OK,
        _ => E_NOTIMPL,
    }
}

/// ID3D10Multithread's methods. A device's calls run one at a time
/// already (the subsystem takes one call at a time), so Enter and Leave
/// have nothing to do; the flag is kept for what it is asked.
pub(super) fn multithread(ctx: &ApiContext, method: &str, this: u32, a: &[u64]) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let Some((Object::Multithread { protected, .. }, _)) = shared.ext.get_mut::<State>().objects.get_mut(&this) else { return 0 };
    match method {
        // (BOOL): the flag as it was.
        "SetMultithreadProtected" => {
            let was = *protected;
            *protected = a.get(1).copied().unwrap_or(0) as u32 != 0;
            u64::from(was)
        }
        "GetMultithreadProtected" => u64::from(*protected),
        _ => 0,
    }
}

/// IDXGIResource's methods, on a buffer's or texture's DXGI side.
pub(super) fn dxgi_resource(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    // A pointer whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(Object::DxgiResource { resource }) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        // (iid, &object): the device, as IDXGIDevice or ID3D11Device.
        "GetDevice" | "GetParent" => {
            let device = owner(ctx, resource);
            match device {
                Some(device) => query_at(ctx, memory, device, w(1), w(2)),
                None => {
                    put_ptr_at(memory, w(2), 0);
                    E_NOINTERFACE
                }
            }
        }
        // There is one process and one device, so the handle that opens
        // the resource elsewhere is the resource's own object.
        // (Not for a desktop duplication's picture: `dda2754`.)
        "GetSharedHandle" => {
            if matches!(object(ctx, resource), Some(Object::Resource { kind, desc, .. }) if misc_flags(kind, &desc) & MISC_RESTRICT_SHARED_RESOURCE != 0) {
                put_ptr_at(memory, w(1), 0);
                return E_INVALIDARG;
            }
            put_ptr_at(memory, w(1), resource);
            S_OK
        }
        // DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT
        "GetUsage" => {
            let _ = memory.write_u32_at(w(1), 0x30);
            S_OK
        }
        "SetEvictionPriority" => S_OK,
        "GetEvictionPriority" => {
            let _ = memory.write_u32_at(w(1), 0x5000_0000);
            S_OK
        }
        // (security attributes, access, name, &handle): an NT handle the
        // program closes with CloseHandle; OpenSharedResource1 takes it.
        "CreateSharedHandle" => {
            if w(4) == 0 {
                return E_INVALIDARG;
            }
            let pid = ctx.shared.borrow().pid;
            // (None: no value left, #1479.)
            let Some(handle) = crate::win32::kobj::with(|k| k.create(pid, crate::win32::kobj::Object::Event { manual: true, signaled: false })) else {
                return E_OUTOFMEMORY;
            };
            ctx.shared.borrow_mut().ext.get_mut::<State>().nt_shared.insert(handle, resource);
            put_ptr_at(memory, w(4), handle);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// Methods of device children: resources, views, states, shaders.
pub(super) fn child(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(object) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        "GetDevice" => {
            // The device that made it.
            let device = owner(ctx, this);
            give_at(ctx, memory, w(1), device.unwrap_or(0));
            0
        }
        "GetType" => {
            let dimension = match object.kind() {
                Kind::Buffer => 1,
                Kind::Texture1D => 2,
                Kind::Texture2D => 3,
                _ => 4,
            };
            let _ = memory.write_u32_at(w(1), dimension);
            0
        }
        "SetEvictionPriority" => 0,
        "GetEvictionPriority" => 0,
        "GetResource" => {
            if let Object::View { resource, .. } = object {
                give_at(ctx, memory, w(1), resource);
            }
            0
        }
        // D3D11_CLASS_INSTANCE_DESC: instance ID and index, type ID,
        // constant buffer, offset, texture, sampler, created.
        "GetDesc" if matches!(object, Object::ClassInstance(_)) => {
            let Object::ClassInstance(i) = &object else { return 0 };
            if w(1) == 0 {
                return 0;
            }
            let fields = [0, i.index, 0, i.data[0], i.data[1], i.data[2], i.data[3], u32::from(i.created)];
            for (k, value) in fields.iter().enumerate() {
                let _ = memory.write_u32_at(w(1) + 4 * k as u64, *value);
            }
            0
        }
        "GetDesc" => {
            let desc = match &object {
                Object::Resource { desc, .. }
                | Object::View { desc, .. }
                | Object::Blend(_, desc)
                | Object::DepthStencil(_, desc)
                | Object::Rasterizer(_, desc)
                | Object::Sampler(_, desc)
                | Object::Query(desc) => desc.clone(),
                _ => Vec::new(),
            };
            if w(1) != 0 {
                let _ = memory.write_bytes_at(w(1), &desc);
            }
            0
        }
        "GetDataSize" => match &object {
            Object::Query(desc) => match le32(desc, 0) {
                0 | 2 | 7 | 8 => 4,
                1 | 3 => 8,
                4 => 16,
                5 => 88,
                _ => 16,
            },
            _ => 0,
        },
        // A class instance a shader created with the linkage declares
        // (name, index), or a new one of a class type with its data where
        // the program says.
        "GetClassInstance" | "CreateClassInstance" => {
            let out = w(if method == "GetClassInstance" { 3 } else { 6 });
            let Object::ClassLinkage(shaders) = &object else { return E_INVALIDARG };
            let name = cstr_at(memory, w(1));
            let instance = if method == "CreateClassInstance" {
                Some(ClassInstance { linkage: this, name: String::new(), index: 0, type_name: name, data: [p(2), p(3), p(4), p(5)], created: true })
            } else {
                shaders.iter().find_map(|shader| {
                    let c = &shader.classes;
                    let declared = c.instances.iter().find(|i| i.name == name)?;
                    let type_name = c.types.get(declared.type_id as usize).map(|t| t.0.clone()).unwrap_or_default();
                    Some(ClassInstance { linkage: this, name: name.clone(), index: p(2), type_name, data: declared.data, created: false })
                })
            };
            match instance {
                Some(instance) => {
                    let va = new_object(ctx, memory, Object::ClassInstance(instance));
                    put_ptr_at(memory, out, va);
                    S_OK
                }
                None => {
                    put_ptr_at(memory, out, 0);
                    E_INVALIDARG
                }
            }
        }
        "GetClassLinkage" => {
            if let Object::ClassInstance(instance) = &object {
                give_at(ctx, memory, w(1), instance.linkage);
            }
            0
        }
        // The name into a buffer of *length (a SIZE_T) bytes (none: the
        // length needed).
        "GetInstanceName" | "GetTypeName" => {
            let Object::ClassInstance(instance) = &object else { return 0 };
            if w(2) == 0 {
                return 0;
            }
            let name = if method == "GetTypeName" { &instance.type_name } else { &instance.name };
            let mut bytes = name.as_bytes().to_vec();
            bytes.push(0);
            if w(1) != 0 {
                let room = memory.read_ptr_at(w(2)).unwrap_or(0).min(1 << 20) as usize;
                if room > 0 {
                    let n = bytes.len().min(room);
                    let mut shown = bytes[..n].to_vec();
                    shown[n - 1] = 0;
                    let _ = memory.write_bytes_at(w(1), &shown);
                }
            }
            put_ptr_at(memory, w(2), bytes.len() as u32);
            0
        }
        _ => {
            if trace() {
                eprintln!("[d3d] {method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

#[cfg(test)]
mod high_tests;
