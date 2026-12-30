use crate::memory::KernelMapper;
use core::{
    alloc::{GlobalAlloc, Layout},
    ptr::NonNull,
};
use linked_list_allocator::Heap;
use spin::Mutex;

static HEAP: Mutex<Option<Heap>> = Mutex::new(None);

pub struct Allocator;

impl Allocator {
    pub unsafe fn init(offset: usize, size: usize) {
        unsafe {
            *HEAP.lock() = Some(Heap::new(offset, size));
        }
    }
}

// User-flow locals are private to the interpreter. Never allocate them from
// the kernel heap. Buffers visible to Redox still have to use user mappings.
#[cfg(kmiri_service)]
unsafe extern "Rust" {
    fn kern_miri_u_active() -> bool;
    fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe {
            #[cfg(kmiri_service)]
            if kern_miri_u_active() {
                return kern_miri_u_alloc(layout.size(), layout.align());
            }
            while let Some(ref mut heap) = *HEAP.lock() {
                match heap.allocate_first_fit(layout) {
                    Ok(ptr) => {
                        let ptr = ptr.as_ptr();
                        #[cfg(all(miri, feature = "kmiri", not(test)))]
                        let ptr = crate::startup::memory::kmiri::object_born(
                            ptr,
                            layout.size(),
                            layout.align(),
                        );
                        return ptr;
                    }
                    Err(()) => {
                        let size = heap.size();
                        super::map_heap(
                            &mut KernelMapper::lock_rw(),
                            crate::kernel_heap_offset() + size,
                            super::KERNEL_HEAP_SIZE,
                        );
                        heap.extend(super::KERNEL_HEAP_SIZE);
                    }
                }
            }
            panic!("__rust_allocate: heap not initialized");
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe {
            #[cfg(kmiri_service)]
            if kern_miri_u_active() {
                return kern_miri_u_dealloc(ptr, layout.size(), layout.align());
            }
            #[cfg(all(miri, feature = "kmiri", not(test)))]
            let ptr = crate::startup::memory::kmiri::object_died(
                ptr,
                layout.size(),
                layout.align(),
            );
            HEAP.lock()
                .as_mut()
                .expect("heap not initialized")
                .deallocate(NonNull::new_unchecked(ptr), layout)
        }
    }
}
