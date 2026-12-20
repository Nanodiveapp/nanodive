//! Background mode (macOS): reads the controls of the front app through the
//! accessibility system and presses them or fills them in directly. The
//! user's own pointer does not move, and nothing has to be aimed by pixel.
//!
//! On other systems `snapshot` returns nothing and the agent works from the
//! screenshot alone.

/// One control the model may use, by number.
pub struct Element {
    #[cfg(target_os = "macos")]
    ptr: mac::Ref,
    pub kind: &'static str,
    pub label: String,
    /// Centre of the control on screen, in points.
    pub cx: f64,
    pub cy: f64,
}

/// The controls of the front app's focused window, as they were when read.
pub struct Tree {
    pub app: String,
    /// The controls are those of a web page, not of the app around it.
    pub web: bool,
    /// The title of the window in front, and the address of its page if it is a browser.
    pub title: String,
    pub url: String,
    pub items: Vec<Element>,
}

impl Tree {
    /// The list given to the model: one control per line, numbered from 1.
    pub fn describe(&self) -> String {
        let mut out = String::new();
        for (i, e) in self.items.iter().enumerate() {
            out.push_str(&format!("#{} {} \"{}\"\n", i + 1, e.kind, e.label));
        }
        out
    }

    pub fn get(&self, id: usize) -> Option<&Element> {
        id.checked_sub(1).and_then(|i| self.items.get(i))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn snapshot() -> Option<Tree> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn front_page() -> Option<(String, String, String)> {
    None
}
#[cfg(not(target_os = "macos"))]
impl Element {
    pub fn press(&self) -> Result<(), String> {
        Err("Background mode is only available on macOS.".into())
    }
    pub fn set_text(&self, _text: &str) -> Result<(), String> {
        Err("Background mode is only available on macOS.".into())
    }
}

#[cfg(target_os = "macos")]
pub use mac::{front_page, snapshot};

#[cfg(target_os = "macos")]
mod mac {
    use super::{Element, Tree};
    use core_foundation::array::{CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFArrayRef};
    use core_foundation::base::{CFGetTypeID, CFRelease, CFRetain, CFTypeRef, TCFType};
    use core_foundation::boolean::{kCFBooleanFalse, kCFBooleanTrue};
    use core_foundation::string::{CFString, CFStringGetTypeID, CFStringRef};
    use core_foundation::url::{CFURLGetString, CFURLGetTypeID, CFURLRef};
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
        fn AXUIElementCopyAttributeValue(element: CFTypeRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
        fn AXUIElementPerformAction(element: CFTypeRef, action: CFStringRef) -> i32;
        fn AXUIElementSetAttributeValue(element: CFTypeRef, attribute: CFStringRef, value: CFTypeRef) -> i32;
        fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
        fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    }
    const AX_POINT: u32 = 1;
    const AX_SIZE: u32 = 2;

    /// An accessibility object this process holds a reference to.
    pub struct Ref(CFTypeRef);
    // The accessibility API may be called from any thread.
    unsafe impl Send for Ref {}
    unsafe impl Sync for Ref {}
    impl Drop for Ref {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }

    /// Reads one attribute. The caller owns the result.
    fn attr(el: CFTypeRef, name: &str) -> Option<Ref> {
        let key = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        let code = unsafe { AXUIElementCopyAttributeValue(el, key.as_concrete_TypeRef(), &mut value) };
        (code == 0 && !value.is_null()).then(|| Ref(value))
    }

    fn text(el: CFTypeRef, name: &str) -> Option<String> {
        let value = attr(el, name)?;
        if unsafe { CFGetTypeID(value.0) } != unsafe { CFStringGetTypeID() } {
            return None;
        }
        let s = unsafe { CFString::wrap_under_get_rule(value.0 as CFStringRef) }.to_string();
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        (!s.is_empty()).then_some(s)
    }

    /// An attribute that holds an address, such as a page's AXURL.
    fn address(el: CFTypeRef, name: &str) -> Option<String> {
        let value = attr(el, name)?;
        if unsafe { CFGetTypeID(value.0) } != unsafe { CFURLGetTypeID() } {
            return None;
        }
        let s = unsafe { CFURLGetString(value.0 as CFURLRef) };
        (!s.is_null()).then(|| unsafe { CFString::wrap_under_get_rule(s) }.to_string())
    }

    fn flag(el: CFTypeRef, name: &str) -> Option<bool> {
        let value = attr(el, name)?;
        unsafe {
            if value.0 == kCFBooleanTrue as CFTypeRef {
                Some(true)
            } else if value.0 == kCFBooleanFalse as CFTypeRef {
                Some(false)
            } else {
                None
            }
        }
    }

    fn pair(el: CFTypeRef, name: &str, kind: u32) -> Option<(f64, f64)> {
        let value = attr(el, name)?;
        let mut out = [0f64; 2];
        (unsafe { AXValueGetValue(value.0, kind, out.as_mut_ptr() as *mut c_void) } != 0).then_some((out[0], out[1]))
    }

    fn children(el: CFTypeRef, name: &str) -> Vec<Ref> {
        let Some(list) = attr(el, name) else { return Vec::new() };
        if unsafe { CFGetTypeID(list.0) } != unsafe { CFArrayGetTypeID() } {
            return Vec::new();
        }
        let array = list.0 as CFArrayRef;
        (0..unsafe { CFArrayGetCount(array) })
            .map(|i| unsafe { CFArrayGetValueAtIndex(array, i) })
            .filter(|p| !p.is_null())
            .map(|p| Ref(unsafe { CFRetain(p) }))
            .collect()
    }

    /// What the model should call a control, or None for things it cannot use.
    fn kind_of(role: &str, subrole: Option<&str>) -> Option<&'static str> {
        Some(match role {
            "AXButton" | "AXMenuButton" | "AXDisclosureTriangle" => "button",
            "AXTextField" if subrole == Some("AXSearchField") => "search field",
            "AXTextField" | "AXTextArea" | "AXComboBox" => "field",
            "AXCheckBox" => "checkbox",
            "AXRadioButton" => "option",
            "AXPopUpButton" => "menu",
            "AXLink" => "link",
            "AXMenuItem" | "AXMenuBarItem" => "menu item",
            "AXSlider" | "AXIncrementor" => "slider",
            _ => return None,
        })
    }

    const MAX_ITEMS: usize = 120;
    const MAX_VISITS: usize = 2500;
    const MAX_DEPTH: usize = 18;

    struct Walk {
        items: Vec<Element>,
        visits: usize,
        deadline: Instant,
    }

    fn walk(el: Ref, depth: usize, w: &mut Walk) {
        w.visits += 1;
        if w.items.len() >= MAX_ITEMS || w.visits > MAX_VISITS || depth > MAX_DEPTH || Instant::now() > w.deadline {
            return;
        }
        let role = text(el.0, "AXRole").unwrap_or_default();
        let subrole = text(el.0, "AXSubrole");
        if let Some(kind) = kind_of(&role, subrole.as_deref()) {
            let label = ["AXTitle", "AXDescription", "AXPlaceholderValue", "AXValue", "AXHelp"].iter().find_map(|a| text(el.0, a));
            let place = pair(el.0, "AXPosition", AX_POINT).zip(pair(el.0, "AXSize", AX_SIZE));
            let enabled = flag(el.0, "AXEnabled").unwrap_or(true);
            let is_field = matches!(kind, "field" | "search field");
            if let (Some(((x, y), (wd, ht))), true) = (place, enabled) {
                if wd >= 4.0 && ht >= 4.0 && (label.is_some() || is_field) {
                    let label: String = label.unwrap_or_default().chars().take(48).collect();
                    let kids = children(el.0, "AXChildren");
                    w.items.push(Element { ptr: el, kind, label, cx: x + wd / 2.0, cy: y + ht / 2.0 });
                    // A menu button's items are worth listing; a plain button's insides are not.
                    if kind == "menu item" {
                        for kid in kids {
                            walk(kid, depth + 1, w);
                        }
                    }
                    return;
                }
            }
        }
        for kid in children(el.0, "AXChildren") {
            walk(kid, depth + 1, w);
        }
    }

    /// The page shown in a browser window, if this is one: the largest web area in it.
    fn web_area(el: &Ref, depth: usize, visits: &mut usize) -> Option<Ref> {
        *visits += 1;
        if depth > 12 || *visits > 600 {
            return None;
        }
        if text(el.0, "AXRole").as_deref() == Some("AXWebArea") {
            let (w, h) = pair(el.0, "AXSize", AX_SIZE)?;
            return (w > 200.0 && h > 150.0).then(|| Ref(unsafe { CFRetain(el.0) }));
        }
        children(el.0, "AXChildren").iter().find_map(|kid| web_area(kid, depth + 1, visits))
    }

    /// The process id and name of the app in front, unless it is this app.
    fn front_app() -> Option<(i32, String)> {
        use objc2::{class, msg_send, runtime::AnyObject};
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
            if app.is_null() {
                return None;
            }
            let pid: i32 = msg_send![app, processIdentifier];
            if pid <= 0 || pid == std::process::id() as i32 {
                return None;
            }
            let name: *mut AnyObject = msg_send![app, localizedName];
            let name = if name.is_null() {
                String::new()
            } else {
                let utf8: *const std::ffi::c_char = msg_send![name, UTF8String];
                if utf8.is_null() { String::new() } else { std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned() }
            };
            Some((pid, name))
        }
    }

    /// Reads the controls of the front app's focused window. Returns None when
    /// there is nothing usable (no permission, no window, or an app that does
    /// not describe itself), and the agent falls back to the screenshot.
    pub fn snapshot() -> Option<Tree> {
        let (pid, app) = front_app()?;
        let root = Ref(unsafe { AXUIElementCreateApplication(pid) });
        if root.0.is_null() {
            std::mem::forget(root);
            return None;
        }
        // A busy app must not hold the agent up.
        unsafe { AXUIElementSetMessagingTimeout(root.0, 0.25) };
        // Chrome, Edge and Electron apps describe their pages only once asked.
        let ask = CFString::new("AXManualAccessibility");
        unsafe { AXUIElementSetAttributeValue(root.0, ask.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef) };
        // Firefox waits for the older signal that an assistive tool is running.
        if app.to_lowercase().contains("firefox") {
            let ask = CFString::new("AXEnhancedUserInterface");
            unsafe { AXUIElementSetAttributeValue(root.0, ask.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef) };
        }
        let window = attr(root.0, "AXFocusedWindow").or_else(|| attr(root.0, "AXMainWindow")).or_else(|| children(root.0, "AXWindows").into_iter().next())?;
        let mut w = Walk { items: Vec::new(), visits: 0, deadline: Instant::now() + Duration::from_millis(450) };
        // In a browser only the page itself is read. The tab strip, bookmarks
        // and address bar name other things the person has open, which are
        // none of the model's business.
        let title = text(window.0, "AXTitle").unwrap_or_default().chars().take(90).collect();
        let page = web_area(&window, 0, &mut 0);
        let web = page.is_some();
        let url = page.as_ref().and_then(|p| address(p.0, "AXURL")).unwrap_or_default();
        walk(page.unwrap_or(window), 0, &mut w);
        // Even with no usable controls, knowing what is in front is worth having.
        Some(Tree { app, web, title, url, items: w.items })
    }

    /// The app in front, its window title, and its page address if it is a
    /// browser: enough to know where "search for ..." or "click login" applies.
    pub fn front_page() -> Option<(String, String, String)> {
        let (pid, app) = front_app()?;
        let root = Ref(unsafe { AXUIElementCreateApplication(pid) });
        if root.0.is_null() {
            std::mem::forget(root);
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(root.0, 0.2) };
        let window = attr(root.0, "AXFocusedWindow").or_else(|| attr(root.0, "AXMainWindow"))?;
        let title = text(window.0, "AXTitle").unwrap_or_default().chars().take(90).collect();
        let url = web_area(&window, 0, &mut 0).and_then(|p| address(p.0, "AXURL")).unwrap_or_default();
        Some((app, title, url))
    }

    impl Element {
        /// Presses the control the way a screen reader would: no pointer involved.
        pub fn press(&self) -> Result<(), String> {
            let action = CFString::new(if matches!(self.kind, "field" | "search field") { "AXConfirm" } else { "AXPress" });
            if matches!(self.kind, "field" | "search field") {
                let key = CFString::new("AXFocused");
                let code = unsafe { AXUIElementSetAttributeValue(self.ptr.0, key.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef) };
                return if code == 0 { Ok(()) } else { Err(format!("could not focus \"{}\"", self.label)) };
            }
            match unsafe { AXUIElementPerformAction(self.ptr.0, action.as_concrete_TypeRef()) } {
                0 => Ok(()),
                code => Err(format!("\"{}\" could not be pressed (code {code})", self.label)),
            }
        }

        /// Replaces a field's text directly.
        pub fn set_text(&self, text: &str) -> Result<(), String> {
            let focus = CFString::new("AXFocused");
            unsafe { AXUIElementSetAttributeValue(self.ptr.0, focus.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef) };
            let key = CFString::new("AXValue");
            let value = CFString::new(text);
            match unsafe { AXUIElementSetAttributeValue(self.ptr.0, key.as_concrete_TypeRef(), value.as_CFTypeRef()) } {
                0 => Ok(()),
                code => Err(format!("\"{}\" did not accept text (code {code})", self.label)),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn roles_map_to_plain_names() {
            assert_eq!(kind_of("AXButton", None), Some("button"));
            assert_eq!(kind_of("AXTextField", Some("AXSearchField")), Some("search field"));
            assert_eq!(kind_of("AXTextField", None), Some("field"));
            assert_eq!(kind_of("AXGroup", None), None);
        }

        /// Reads whatever app is in front. Run by hand: needs Accessibility permission.
        #[test]
        #[ignore]
        fn reads_the_front_app() {
            let t0 = Instant::now();
            let tree = snapshot().expect("a front app with controls");
            println!("{} controls in {} after {:?}\ntitle: {}\nurl: {}\n{}", tree.items.len(), tree.app, t0.elapsed(), tree.title, tree.url, tree.describe());
            println!("front page: {:?}", front_page());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_tree_describes_nothing() {
        let tree = Tree { app: "Test".into(), web: false, title: String::new(), url: String::new(), items: Vec::new() };
        assert_eq!(tree.describe(), "");
        assert!(tree.get(0).is_none() && tree.get(1).is_none());
    }
}
