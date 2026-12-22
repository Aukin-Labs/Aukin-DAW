//! Referencia a la ventana principal para los diálogos del sistema.

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};

#[derive(Clone, Copy)]
pub(super) struct Parent {
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

impl Parent {
    pub(super) fn of(frame: &eframe::Frame) -> Option<Self> {
        Some(Self {
            window: frame.window_handle().ok()?.as_raw(),
            display: frame.display_handle().ok()?.as_raw(),
        })
    }
}

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: es la ventana principal, que vive mientras exista la app que guarda esto.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: igual que la ventana.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}
