#[allow(non_snake_case)]
pub mod sys {
    use core::ffi::c_void;
    /// # Safety
    /// Does nothing.
    pub unsafe fn uxTaskPriorityGet(_: *mut c_void) -> u32 {
        0
    }
    /// # Safety
    /// Does nothing.
    pub unsafe fn vTaskPrioritySet(_: *mut c_void, _: u32) {}
    /// # Safety
    /// Not random.
    pub unsafe fn esp_random() -> u32 {
        4
    }
}
