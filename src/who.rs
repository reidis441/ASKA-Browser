//! Подтверждение Windows: PIN, лицо или отпечаток, прежде чем показать сохранённый пароль.
use windows::{core::{factory, HSTRING}, Foundation::IAsyncOperation, Security::Credentials::UI::*, Win32::{Foundation::HWND, System::{Com::*, WinRT::IUserConsentVerifierInterop}}};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who { Yes, No, /// в Windows не настроены ни PIN, ни отпечаток, ни лицо
    Unset }

/// Окно Windows с просьбой подтвердить личность. Ждёт ответа, поэтому только из отдельного потока
pub fn ask(h: isize, why: &str) -> Who {
    // При проверках системных окон не показываем
    #[cfg(lab)] if std::env::var_os("ASKA_TEST").is_some() { return if std::env::var_os("ASKA_WHO").is_some() { Who::Yes } else { Who::No }; }
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let r = (|| -> windows::core::Result<Who> {
        match UserConsentVerifier::CheckAvailabilityAsync()?.get()? { UserConsentVerifierAvailability::Available => {} UserConsentVerifierAvailability::DeviceBusy => return Ok(Who::No), _ => return Ok(Who::Unset) }
        let f = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
        let a: IAsyncOperation<UserConsentVerificationResult> = unsafe { f.RequestVerificationForWindowAsync(HWND(h as _), &HSTRING::from(why))? };
        Ok(if a.get()? == UserConsentVerificationResult::Verified { Who::Yes } else { Who::No })
    })();
    unsafe { CoUninitialize(); } r.unwrap_or(Who::No)
}
