//! Direct2D effects for the compositor: the glass gets its colours back (saturation), a list melts away at its ends.
use std::cell::RefCell;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COMPOSITE_MODE_DESTINATION_IN;
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1Composite, CLSID_D2D1Saturation};
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

#[derive(Clone, Copy)]
enum Val {
    F(f32),
    U(u32),
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Fx {
    name: RefCell<HSTRING>,
    id: GUID,
    vals: Vec<Val>,
    from: Vec<IGraphicsEffectSource>,
}

impl IGraphicsEffectSource_Impl for Fx_Impl {}
impl IGraphicsEffect_Impl for Fx_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}
impl IGraphicsEffectD2D1Interop_Impl for Fx_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _name: &PCWSTR, _index: *mut u32, _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.vals.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match self.vals.get(index as usize) {
            Some(Val::F(v)) => PropertyValue::CreateSingle(*v)?.cast(),
            Some(Val::U(v)) => PropertyValue::CreateUInt32(*v)?.cast(),
            None => Err(E_BOUNDS.into()),
        }
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.from.get(index as usize).cloned().ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.from.len() as u32)
    }
}

fn make(id: GUID, vals: Vec<Val>, from: Vec<IGraphicsEffectSource>) -> IGraphicsEffect {
    Fx { name: RefCell::new(HSTRING::new()), id, vals, from }.into()
}

pub fn saturation(src: IGraphicsEffectSource, by: f32) -> IGraphicsEffect {
    make(CLSID_D2D1Saturation, vec![Val::F(by)], vec![src])
}

/// `src`, only where `mask` is.
pub fn within(src: IGraphicsEffectSource, mask: IGraphicsEffectSource) -> IGraphicsEffect {
    make(CLSID_D2D1Composite, vec![Val::U(D2D1_COMPOSITE_MODE_DESTINATION_IN.0 as u32)], vec![src, mask])
}
