#![cfg(windows)]

use std::ffi::c_void;
use std::mem::ManuallyDrop;

use miravryn_media::{D3d12FramePointers, D3d12HwFrameHandle, SharedD3d12Device};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BOX, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
    D3D12_RESOURCE_BARRIER_FLAG_NONE, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATES,
    D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ID3D12CommandAllocator, ID3D12CommandList,
    ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

/// Shared COM handle lending `wgpu`'s `ID3D12Device` to FFmpeg `AV_HWDEVICE_TYPE_D3D12VA`.
/// Keeps a cloned `wgpu::Device` alive *after* the raw `ID3D12Device` field so `wgpu_hal`'s
/// `Arc<D3D12Lib>` (`FreeLibrary(d3d12.dll)`) cannot unload before FFmpeg releases `ID3D12Device`.
#[derive(Debug, Clone)]
pub struct Dx12SharedDeviceHandle {
    device: ID3D12Device,
    _keepalive_wgpu_device: wgpu::Device,
}

// SAFETY: `ID3D12Device` is free-threaded in Direct3D 12; COM AddRef/Release are thread-safe.
unsafe impl Send for Dx12SharedDeviceHandle {}
unsafe impl Sync for Dx12SharedDeviceHandle {}

impl SharedD3d12Device for Dx12SharedDeviceHandle {
    unsafe fn clone_device_addref_raw(&self) -> *mut c_void {
        Interface::into_raw(self.device.clone())
    }
}

/// Persistent GPU-to-GPU D3D12VA -> `wgpu::Texture` (`NV12`) copier (Tier 1B, zero CPU readback).
pub struct Dx12Interoperator {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    cmd_alloc: ID3D12CommandAllocator,
    cmd_list: ID3D12GraphicsCommandList,
    copy_fence: ID3D12Fence,
    fence_event: HANDLE,
    next_fence_value: u64,
    dest_resource: Option<ID3D12Resource>,
    dest_tex_w: u32,
    dest_tex_h: u32,
    dest_bound_by_wgpu: bool,
    in_flight_lease: Option<(u64, D3d12HwFrameHandle)>,
}

impl std::fmt::Debug for Dx12Interoperator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dx12Interoperator")
            .field("dest_tex_w", &self.dest_tex_w)
            .field("dest_tex_h", &self.dest_tex_h)
            .field("next_fence_value", &self.next_fence_value)
            .finish()
    }
}

// SAFETY: Access is confined to the single GPU presenter/render thread, and all D3D12 COM objects
// are destroyed only after `wait_in_flight()` drains pending GPU work.
unsafe impl Send for Dx12Interoperator {}

impl Dx12Interoperator {
    /// Extracts D3D12 device/queue handles from a DX12-backed `wgpu::Device` if active.
    pub fn try_from_wgpu_device(device: &wgpu::Device) -> Result<Option<Self>, String> {
        // SAFETY: Querying HAL backend from a live `wgpu::Device`.
        let hal_guard = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() };
        let Some(ref hal_dev) = hal_guard else {
            return Ok(None);
        };

        let raw_device = hal_dev.raw_device().clone();
        let raw_queue = hal_dev.raw_queue().clone();
        drop(hal_guard);

        // SAFETY: Direct3D 12 object creation on valid `ID3D12Device`.
        unsafe {
            let cmd_alloc: ID3D12CommandAllocator = raw_device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .map_err(|e| format!("CreateCommandAllocator failed: {e}"))?;
            let cmd_list: ID3D12GraphicsCommandList = raw_device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &cmd_alloc, None)
                .map_err(|e| format!("CreateCommandList failed: {e}"))?;
            cmd_list
                .Close()
                .map_err(|e| format!("initial cmd_list.Close failed: {e}"))?;

            let copy_fence: ID3D12Fence = raw_device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .map_err(|e| format!("CreateFence failed: {e}"))?;
            let fence_event = CreateEventW(None, false, false, PCWSTR::null())
                .map_err(|e| format!("CreateEventW failed: {e}"))?;

            Ok(Some(Self {
                device: raw_device,
                queue: raw_queue,
                cmd_alloc,
                cmd_list,
                copy_fence,
                fence_event,
                next_fence_value: 1,
                dest_resource: None,
                dest_tex_w: 0,
                dest_tex_h: 0,
                dest_bound_by_wgpu: false,
                in_flight_lease: None,
            }))
        }
    }

    pub fn shared_device_handle(&self, wgpu_device: &wgpu::Device) -> Dx12SharedDeviceHandle {
        Dx12SharedDeviceHandle {
            device: self.device.clone(),
            _keepalive_wgpu_device: wgpu_device.clone(),
        }
    }

    pub fn mark_drawn_by_wgpu(&mut self) {
        self.dest_bound_by_wgpu = true;
    }

    /// Waits on `copy_fence` for the prior frame's intra-GPU copy, then drops its FFmpeg lease.
    pub fn wait_and_release_in_flight(&mut self) {
        if let Some((fence_val, lease)) = self.in_flight_lease.take() {
            // SAFETY: `copy_fence` and `fence_event` are valid owned Win32 handles.
            unsafe {
                if self.copy_fence.GetCompletedValue() < fence_val
                    && self
                        .copy_fence
                        .SetEventOnCompletion(fence_val, self.fence_event)
                        .is_ok()
                {
                    let _ = WaitForSingleObject(self.fence_event, INFINITE);
                }
            }
            drop(lease);
        }
    }

    /// Ensures a persistent `DXGI_FORMAT_NV12` resource (`align_up(2)`) exists and returns an imported
    /// `wgpu::Texture` if newly allocated.
    pub fn ensure_nv12_texture(
        &mut self,
        wgpu_device: &wgpu::Device,
        tex_w: u32,
        tex_h: u32,
    ) -> Result<Option<wgpu::Texture>, String> {
        if self.dest_resource.is_some() && self.dest_tex_w == tex_w && self.dest_tex_h == tex_h {
            return Ok(None);
        }

        // Wait for any GPU copy touching the old destination texture before replacing it.
        self.wait_and_release_in_flight();

        let heap_props = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            CPUPageProperty: Default::default(),
            MemoryPoolPreference: Default::default(),
            CreationNodeMask: 1,
            VisibleNodeMask: 1,
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: u64::from(tex_w),
            Height: tex_h,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: Default::default(),
            Flags: D3D12_RESOURCE_FLAG_NONE,
        };

        let mut res: Option<ID3D12Resource> = None;
        // SAFETY: Committed DEFAULT heap NV12 texture in initial `COMMON` state.
        unsafe {
            self.device
                .CreateCommittedResource(
                    &heap_props,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut res,
                )
                .map_err(|e| format!("CreateCommittedResource NV12 failed: {e}"))?;
        }
        let resource = res.ok_or_else(|| "CreateCommittedResource returned None".to_owned())?;

        let extent = wgpu::Extent3d {
            width: tex_w,
            height: tex_h,
            depth_or_array_layers: 1,
        };
        let wgpu_desc = wgpu::TextureDescriptor {
            label: Some("miravryn-dx12-nv12"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::NV12,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };

        // SAFETY: Wrapping the committed `ID3D12Resource` created on the same `ID3D12Device`.
        let wgpu_tex = unsafe {
            let hal_guard = wgpu_device
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(|| "wgpu device lost Dx12 backend".to_owned())?;
            let hal_tex = wgpu::hal::dx12::Device::texture_from_raw(
                resource.clone(),
                wgpu::TextureFormat::NV12,
                wgpu::TextureDimension::D2,
                extent,
                1,
                1,
            );
            drop(hal_guard);
            wgpu_device.create_texture_from_hal::<wgpu::hal::api::Dx12>(hal_tex, &wgpu_desc)
        };

        self.dest_resource = Some(resource);
        self.dest_tex_w = tex_w;
        self.dest_tex_h = tex_h;
        self.dest_bound_by_wgpu = false;
        Ok(Some(wgpu_tex))
    }

    /// Executes an asynchronous GPU-only NV12 copy (Plane 0 Y + Plane 1 UV) from FFmpeg's D3D12VA
    /// decoded resource into `self.dest_resource`, waiting on FFmpeg's decode fence on GPU.
    pub fn copy_d3d12va_frame(&mut self, handle: D3d12HwFrameHandle) -> Result<(), String> {
        let ptrs: D3d12FramePointers = handle
            .raw_d3d12_info()
            .ok_or_else(|| "missing AVD3D12VAFrame pointers in D3d12HwFrameHandle".to_owned())?;
        if ptrs.texture_ptr.is_null() {
            return Err("AVD3D12VAFrame texture pointer is null".to_owned());
        }

        // Release the prior frame's FFmpeg lease before reusing `cmd_alloc` and `dest_resource`.
        self.wait_and_release_in_flight();

        let dest = self
            .dest_resource
            .as_ref()
            .ok_or_else(|| "NV12 destination resource not initialized".to_owned())?
            .clone();

        // SAFETY: Pointers come directly from `handle`, kept alive in `in_flight_lease` until `copy_fence`.
        unsafe {
            let src_ref = ID3D12Resource::from_raw_borrowed(&ptrs.texture_ptr)
                .ok_or_else(|| "failed borrowing source ID3D12Resource".to_owned())?;
            let src_desc = src_ref.GetDesc();
            let array_len = u32::from(src_desc.DepthOrArraySize.max(1));
            let plane0_sub = ptrs.subresource_index;
            let plane1_sub = plane0_sub + array_len;

            self.cmd_alloc
                .Reset()
                .map_err(|e| format!("CommandAllocator::Reset failed: {e}"))?;
            self.cmd_list
                .Reset(&self.cmd_alloc, None)
                .map_err(|e| format!("CommandList::Reset failed: {e}"))?;

            let wgpu_state: D3D12_RESOURCE_STATES = if self.dest_bound_by_wgpu {
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
                    | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
            } else {
                D3D12_RESOURCE_STATE_COMMON
            };

            transition_barrier(
                &self.cmd_list,
                &dest,
                wgpu_state,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );

            // Plane 0 (Y) + Plane 1 (UV) intra-GPU copies clamped cleanly to dest NV12 dimensions
            // so macroblock-aligned decoder surfaces (e.g. 1088x2400 -> 1080x2400) never fail.
            let copy_w = self.dest_tex_w.min(src_desc.Width as u32);
            let copy_h = self.dest_tex_h.min(src_desc.Height);
            let plane0_box = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: copy_w,
                bottom: copy_h,
                back: 1,
            };
            let plane1_box = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: (copy_w / 2).max(1),
                bottom: (copy_h / 2).max(1),
                back: 1,
            };
            copy_subresource(&self.cmd_list, &dest, 0, src_ref, plane0_sub, &plane0_box);
            copy_subresource(&self.cmd_list, &dest, 1, src_ref, plane1_sub, &plane1_box);

            transition_barrier(
                &self.cmd_list,
                &dest,
                D3D12_RESOURCE_STATE_COPY_DEST,
                wgpu_state,
            );

            self.cmd_list
                .Close()
                .map_err(|e| format!("CommandList::Close failed: {e}"))?;

            if !ptrs.fence_ptr.is_null()
                && let Some(dec_fence) = ID3D12Fence::from_raw_borrowed(&ptrs.fence_ptr)
            {
                self.queue
                    .Wait(dec_fence, ptrs.fence_value)
                    .map_err(|e| format!("ID3D12CommandQueue::Wait(decode_fence) failed: {e}"))?;
            }

            let raw_list: ID3D12CommandList = self.cmd_list.cast().map_err(|e| e.to_string())?;
            self.queue.ExecuteCommandLists(&[Some(raw_list)]);

            let sig = self.next_fence_value;
            self.next_fence_value += 1;
            self.queue
                .Signal(&self.copy_fence, sig)
                .map_err(|e| format!("ID3D12CommandQueue::Signal failed: {e}"))?;

            self.in_flight_lease = Some((sig, handle));
        }

        Ok(())
    }
}

impl Drop for Dx12Interoperator {
    fn drop(&mut self) {
        self.wait_and_release_in_flight();
        if !self.fence_event.is_invalid() {
            // SAFETY: `fence_event` was created by `CreateEventW` and is closed once on Drop.
            unsafe {
                let _ = CloseHandle(self.fence_event);
            }
        }
    }
}

unsafe fn copy_subresource(
    cmd_list: &ID3D12GraphicsCommandList,
    dst: &ID3D12Resource,
    dst_subresource: u32,
    src: &ID3D12Resource,
    src_subresource: u32,
    src_box: &D3D12_BOX,
) {
    let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(dst.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: dst_subresource,
        },
    };
    let src_loc = D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(src.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: src_subresource,
        },
    };
    // SAFETY: Subresources and `src_box` stay strictly within `src` and `dst` extents.
    unsafe {
        cmd_list.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, Some(src_box));
    }
    drop(ManuallyDrop::into_inner(dst_loc.pResource));
    drop(ManuallyDrop::into_inner(src_loc.pResource));
}

unsafe fn transition_barrier(
    cmd_list: &ID3D12GraphicsCommandList,
    res: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    if before == after {
        return;
    }
    let transition = D3D12_RESOURCE_TRANSITION_BARRIER {
        pResource: ManuallyDrop::new(Some(res.clone())),
        Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
        StateBefore: before,
        StateAfter: after,
    };
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(transition),
        },
    };
    // SAFETY: Resource barrier transitions valid resource across all subresources cleanly.
    unsafe {
        cmd_list.ResourceBarrier(std::slice::from_ref(&barrier));
        let trans_inner = ManuallyDrop::into_inner(barrier.Anonymous.Transition);
        drop(ManuallyDrop::into_inner(trans_inner.pResource));
    }
}
