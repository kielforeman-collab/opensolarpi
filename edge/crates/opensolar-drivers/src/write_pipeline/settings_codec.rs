#[allow(unused_imports)]
use super::*;

/// Group setting indices by the declared block covering them
/// (`settings_blocks` first, then holding `read_blocks`), returning
/// `(span_start, span_count, setting_indices)` trimmed to the
/// settings actually in the block. Settings covered by no usable
/// block (or crossing a block edge) form singleton groups, which
/// preserves the old one-transaction-per-setting behaviour for them.
pub(super) fn settings_read_groups(profile: &DeviceProfile) -> Vec<(u16, u16, Vec<usize>)> {
    let blocks: Vec<&opensolar_core::RegisterBlock> = profile
        .settings_blocks
        .iter()
        .chain(profile.read_blocks.iter())
        .filter(|b| b.space == RegisterSpace::Holding && (1..=125).contains(&b.count))
        .collect();
    let mut by_block: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    let mut groups: Vec<(u16, u16, Vec<usize>)> = Vec::new();
    for (i, s) in profile.settings.iter().enumerate() {
        let width = register_width(s.data_type) as u32;
        let addr = s.address as u32;
        match blocks
            .iter()
            .position(|b| addr >= b.start as u32 && addr + width <= b.start as u32 + b.count as u32)
        {
            Some(b) => by_block[b].push(i),
            None => groups.push((s.address, width as u16, vec![i])),
        }
    }
    for idxs in by_block.into_iter().filter(|g| !g.is_empty()) {
        let start = idxs
            .iter()
            .map(|&i| profile.settings[i].address)
            .min()
            .unwrap();
        let end = idxs
            .iter()
            .map(|&i| {
                profile.settings[i].address as u32
                    + register_width(profile.settings[i].data_type) as u32
            })
            .max()
            .unwrap();
        groups.push((start, (end - start as u32) as u16, idxs));
    }
    groups.sort_by_key(|(start, _, _)| *start);
    groups
}
pub(super) fn register_width(dt: DataType) -> u16 {
    match dt {
        DataType::U16 | DataType::I16 => 1,
        DataType::U32Be | DataType::I32Be | DataType::U32Le | DataType::I32Le => 2,
        // Str settings are rejected by profile validation (the write
        // pipeline is numeric-only), so this is unreachable for a valid
        // profile; 1 keeps the width sane if one ever slips through.
        DataType::Str => 1,
    }
}
pub(super) fn decode_setting_value(setting: &SettingBinding, regs: &[u16]) -> Option<f64> {
    let base: f64 = match setting.data_type {
        DataType::U16 => *regs.first()? as f64,
        DataType::I16 => (*regs.first()? as i16) as f64,
        DataType::U32Be => {
            if regs.len() < 2 {
                return None;
            }
            (((regs[0] as u32) << 16) | (regs[1] as u32)) as f64
        }
        DataType::I32Be => {
            if regs.len() < 2 {
                return None;
            }
            ((((regs[0] as u32) << 16) | (regs[1] as u32)) as i32) as f64
        }
        DataType::U32Le => {
            if regs.len() < 2 {
                return None;
            }
            (((regs[1] as u32) << 16) | (regs[0] as u32)) as f64
        }
        DataType::I32Le => {
            if regs.len() < 2 {
                return None;
            }
            ((((regs[1] as u32) << 16) | (regs[0] as u32)) as i32) as f64
        }
        // Str settings are rejected by profile validation; a string
        // has no numeric decode.
        DataType::Str => return None,
    };
    Some((base * setting.scale * 1000.0).round() / 1000.0)
}
pub(super) fn encode_setting_value(
    setting: &SettingBinding,
    value: f64,
) -> Result<Vec<u16>, String> {
    if setting.scale.abs() < 1e-12 {
        return Err("Invalid setting scale factor 0".into());
    }
    let scaled = (value / setting.scale).round();
    match setting.data_type {
        DataType::U16 => {
            if scaled < 0.0 || scaled > u16::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u16 range"));
            }
            Ok(vec![scaled as u16])
        }
        DataType::I16 => {
            if scaled < i16::MIN as f64 || scaled > i16::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i16 range"));
            }
            Ok(vec![(scaled as i16) as u16])
        }
        DataType::U32Be => {
            if scaled < 0.0 || scaled > u32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u32 range"));
            }
            let raw = scaled as u32;
            Ok(vec![(raw >> 16) as u16, (raw & 0xFFFF) as u16])
        }
        DataType::I32Be => {
            if scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i32 range"));
            }
            let raw = (scaled as i32) as u32;
            Ok(vec![(raw >> 16) as u16, (raw & 0xFFFF) as u16])
        }
        DataType::U32Le => {
            if scaled < 0.0 || scaled > u32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u32 range"));
            }
            let raw = scaled as u32;
            Ok(vec![(raw & 0xFFFF) as u16, (raw >> 16) as u16])
        }
        DataType::I32Le => {
            if scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i32 range"));
            }
            let raw = (scaled as i32) as u32;
            Ok(vec![(raw & 0xFFFF) as u16, (raw >> 16) as u16])
        }
        // The write pipeline is numeric-only; string settings are
        // rejected by profile validation.
        DataType::Str => Err("string settings are not supported by the write pipeline".into()),
    }
}
