//! Regression tests for `CpuToGpu` staging memory-type selection, multi-candidate
//! heap-size-guarded fallback (`gpu-allocator`), and aligned Vulkan resource-budget
//! prechecking (`wgpu-hal`).

use ash::vk;
use wgpu::hal::vulkan::nvf_cpu_to_gpu_test_support::{
    cpu_to_gpu_budget_memory_type_bits, cpu_to_gpu_memory_type_candidates, try_allocate_in_order,
    AllocationError,
};
use wgpu::hal::DeviceError;

fn hv_hc() -> vk::MemoryPropertyFlags {
    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
}

fn mem_type(flags: vk::MemoryPropertyFlags, heap_index: u32) -> vk::MemoryType {
    vk::MemoryType::default()
        .property_flags(flags)
        .heap_index(heap_index)
}

#[test]
fn prefers_wc_then_cached_then_device_local_and_filters_bits() {
    let types = [
        (0, vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (1, hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (2, hv_hc() | vk::MemoryPropertyFlags::HOST_CACHED),
        (3, hv_hc()),
        (4, hv_hc() | vk::MemoryPropertyFlags::PROTECTED),
        (5, hv_hc() | vk::MemoryPropertyFlags::LAZILY_ALLOCATED),
    ];
    let cands = cpu_to_gpu_memory_type_candidates(types, 0b11_1111);
    assert_eq!(cands.as_slice(), &[3, 2, 1]);

    // Excluding type 3 via memory_type_bits falls directly to cached host RAM (2) then DEVICE_LOCAL (1).
    let masked = cpu_to_gpu_memory_type_candidates(types, 0b00_0111);
    assert_eq!(masked.as_slice(), &[2, 1]);
}

#[test]
fn exhausted_shared_host_heap_falls_back_past_wc_and_cached_to_device_local() {
    let types = [
        (0, vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (1, hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (2, hv_hc() | vk::MemoryPropertyFlags::HOST_CACHED),
        (3, hv_hc()),
    ];
    let heaps = [8_000u64, 4_000, 2_000, 2_000];
    let cands = cpu_to_gpu_memory_type_candidates(types, 0b1111);
    assert_eq!(cands.as_slice(), &[3, 2, 1]);

    // Both WC (3) and cached (2) share an exhausted host heap -> must walk all the way to DEVICE_LOCAL (1).
    let mut attempted = Vec::new();
    let chosen = try_allocate_in_order(
        cands.as_slice(),
        1_024,
        |i| heaps[i],
        |i| {
            attempted.push(i);
            if i == 1 {
                Ok(i)
            } else {
                Err(AllocationError::OutOfMemory)
            }
        },
    )
    .expect("exhausted host heap must fall back past both host types to DEVICE_LOCAL");
    assert_eq!(chosen, 1);
    assert_eq!(attempted, vec![3, 2, 1]);
}

#[test]
fn heap_size_guard_skips_undersized_host_heap_for_all_candidates() {
    let types = [
        (0, vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (1, hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (2, hv_hc() | vk::MemoryPropertyFlags::HOST_CACHED),
        (3, hv_hc()),
    ];
    let heaps = [8_000u64, 4_000, 2_000, 2_000];
    let cands = cpu_to_gpu_memory_type_candidates(types, 0b1111);

    let mut attempted = Vec::new();
    let chosen = try_allocate_in_order(
        cands.as_slice(),
        3_000,
        |i| heaps[i],
        |i| {
            attempted.push(i);
            Ok(i)
        },
    )
    .expect("heap-size guard must skip undersized host heap and allocate on DEVICE_LOCAL");
    assert_eq!(chosen, 1);
    assert_eq!(attempted, vec![1]);

    // When every candidate heap is smaller than size, returns OutOfMemory without invoking allocate.
    let mut attempted_huge = Vec::new();
    let res: Result<usize, AllocationError> = try_allocate_in_order(
        cands.as_slice(),
        10_000,
        |i| heaps[i],
        |i| {
            attempted_huge.push(i);
            Ok(i)
        },
    );
    assert!(matches!(res, Err(AllocationError::OutOfMemory)));
    assert!(attempted_huge.is_empty());
}

#[test]
fn uma_all_device_local_selects_device_local_candidate() {
    let types = [
        (0, vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (1, hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL),
        (2, hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_CACHED),
    ];
    let cands = cpu_to_gpu_memory_type_candidates(types, 0b111);
    assert_eq!(cands.as_slice(), &[1, 2]);
    let chosen = try_allocate_in_order(cands.as_slice(), 512, |_| 16_000, Ok)
        .expect("UMA with only DEVICE_LOCAL host-coherent memory should succeed");
    assert_eq!(chosen, 1);
}

#[test]
fn wgpu_hal_budget_precheck_matches_gpu_allocator_priority_and_fallback() {
    // Heap 0: DEVICE_LOCAL VRAM (99% full); Heap 1: host system RAM (1% full).
    let types = [
        mem_type(vk::MemoryPropertyFlags::DEVICE_LOCAL, 0),
        mem_type(hv_hc() | vk::MemoryPropertyFlags::DEVICE_LOCAL, 0),
        mem_type(hv_hc() | vk::MemoryPropertyFlags::HOST_CACHED, 1),
        mem_type(hv_hc(), 1),
    ];
    let req = vk::MemoryRequirements::default()
        .size(100)
        .memory_type_bits(0b1111);
    let cands = cpu_to_gpu_memory_type_candidates(
        types.iter().enumerate().map(|(i, ty)| (i, ty.property_flags)),
        req.memory_type_bits,
    );
    assert_eq!(cands.as_slice(), &[3, 2, 1]);

    // Both compatible types on the host heap remain eligible.
    let host_mask = cpu_to_gpu_budget_memory_type_bits(
        cands.as_slice(),
        &types,
        &[990, 100],
        &[1_000, 10_000],
        &req,
        90,
    )
    .unwrap();
    assert_eq!(host_mask, 0b1100);

    // The early host types could still allocate from existing blocks on their
    // over-budget heap. The exact mask passed to the allocator must exclude them.
    let unfiltered = try_allocate_in_order(cands.as_slice(), req.size, |_| 1_000, Ok).unwrap();
    assert_eq!(types[unfiltered].heap_index, 1);
    let memory_type_bits = cpu_to_gpu_budget_memory_type_bits(
        cands.as_slice(),
        &types,
        &[100, 950],
        &[1_000, 1_000],
        &req,
        90,
    )
    .expect("DEVICE_LOCAL heap has budget headroom");
    let eligible = cpu_to_gpu_memory_type_candidates(
        types.iter().enumerate().map(|(i, ty)| (i, ty.property_flags)),
        memory_type_bits,
    );
    let chosen = try_allocate_in_order(eligible.as_slice(), req.size, |_| 1_000, Ok)
        .expect("the allocator can allocate on the permitted heap");
    assert_eq!((chosen, types[chosen].heap_index), (1, 0));

    // 3. Rejects OutOfMemory only when ALL compatible candidate heaps exceed threshold.
    assert!(matches!(
        cpu_to_gpu_budget_memory_type_bits(
            cands.as_slice(),
            &types,
            &[950, 950],
            &[1_000, 1_000],
            &req,
            90,
        ),
        Err(DeviceError::OutOfMemory)
    ));
}
