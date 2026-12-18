// autounattend.xml for "Bypass Windows 11 requirements", modelled on Rufus
// (src/wue.c, CreateUnattendXml). Rufus writes the LabConfig keys into
// boot.wim's registry; we have no WIM writer, so we use the other standard
// route: Windows Setup reads autounattend.xml from the root of removable
// drives by itself and runs it in the windowsPE pass.
//
// What it does:
// - windowsPE: LabConfig BypassTPMCheck / BypassSecureBootCheck / BypassRAMCheck,
//   plus Rufus's UserData (accept the EULA, empty product key).
// - specialize: OOBE\BypassNRO, so setup doesn't insist on a network.
// - oobeSystem: a local administrator account with a blank password that
//   must be changed at first sign-in, so no Microsoft account is needed.

/// Characters Windows doesn't allow in user names (Rufus' USERNAME_INVALID_CHARS).
const INVALID: &str = "/\\[]:|<>+=;,?*%@\"";
const RESERVED: &[&str] = &[
    "administrator", "guest", "defaultaccount", "wdagutilityaccount", "helpassistant", "krbtgt", "local",
    "none", "system",
];
pub const DEFAULT_USER: &str = "User";

/// Checks a local account name. Ok(clean name) or Err(untranslated reason).
pub fn check_user_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name for the local account".into());
    }
    if name.chars().count() > 20 {
        return Err("The account name can have at most 20 characters".into());
    }
    if name.chars().any(|c| INVALID.contains(c) || c.is_control()) || name.ends_with('.') {
        return Err("The account name can't contain / \\ [ ] : | < > + = ; , ? * % @ \" or end with a dot".into());
    }
    if RESERVED.contains(&name.to_lowercase().as_str()) {
        return Err("This account name is reserved by Windows".into());
    }
    Ok(name.to_string())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// WIM <ARCH> value -> unattend processorArchitecture.
pub fn arch_name(wim_arch: Option<u32>) -> &'static str {
    match wim_arch {
        Some(0) => "x86",
        Some(12) => "arm64",
        _ => "amd64",
    }
}

pub fn bypass_xml(arch: &str, user: &str) -> String {
    let user = xml_escape(user);
    let component = |name: &str| {
        format!(
            "    <component name=\"{name}\" processorArchitecture=\"{arch}\" language=\"neutral\" \
             xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" \
             publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n"
        )
    };
    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    x.push_str("<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">\n");

    x.push_str("  <settings pass=\"windowsPE\">\n");
    x.push_str(&component("Microsoft-Windows-Setup"));
    x.push_str("      <UserData>\n        <ProductKey>\n          <Key />\n        </ProductKey>\n");
    x.push_str("        <AcceptEula>true</AcceptEula>\n      </UserData>\n");
    x.push_str("      <RunSynchronous>\n");
    for (i, key) in ["BypassTPMCheck", "BypassSecureBootCheck", "BypassRAMCheck"].iter().enumerate() {
        x.push_str(&format!(
            "        <RunSynchronousCommand wcm:action=\"add\">\n          <Order>{}</Order>\n          \
             <Path>reg add HKLM\\SYSTEM\\Setup\\LabConfig /v {} /t REG_DWORD /d 1 /f</Path>\n        \
             </RunSynchronousCommand>\n",
            i + 1,
            key
        ));
    }
    x.push_str("      </RunSynchronous>\n    </component>\n  </settings>\n");

    x.push_str("  <settings pass=\"specialize\">\n");
    x.push_str(&component("Microsoft-Windows-Deployment"));
    x.push_str(
        "      <RunSynchronous>\n        <RunSynchronousCommand wcm:action=\"add\">\n          <Order>1</Order>\n          \
         <Path>reg add \"HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\OOBE\" /v BypassNRO /t REG_DWORD /d 1 /f</Path>\n        \
         </RunSynchronousCommand>\n      </RunSynchronous>\n    </component>\n  </settings>\n",
    );

    x.push_str("  <settings pass=\"oobeSystem\">\n");
    x.push_str(&component("Microsoft-Windows-Shell-Setup"));
    x.push_str("      <UserAccounts>\n        <LocalAccounts>\n          <LocalAccount wcm:action=\"add\">\n");
    x.push_str(&format!("            <Name>{user}</Name>\n            <DisplayName>{user}</DisplayName>\n"));
    x.push_str("            <Group>Administrators;Power Users</Group>\n");
    // Base64 of UTF-16LE "Password": the encoding of an empty password.
    x.push_str("            <Password>\n              <Value>UABhAHMAcwB3AG8AcgBkAA==</Value>\n");
    x.push_str("              <PlainText>false</PlainText>\n            </Password>\n");
    x.push_str("          </LocalAccount>\n        </LocalAccounts>\n      </UserAccounts>\n");
    x.push_str("      <FirstLogonCommands>\n");
    for (i, cmd) in [format!("net user &quot;{user}&quot; /logonpasswordchg:yes"), "net accounts /maxpwage:unlimited".into()]
        .iter()
        .enumerate()
    {
        x.push_str(&format!(
            "        <SynchronousCommand wcm:action=\"add\">\n          <Order>{}</Order>\n          \
             <CommandLine>{}</CommandLine>\n        </SynchronousCommand>\n",
            i + 1,
            cmd
        ));
    }
    x.push_str("      </FirstLogonCommands>\n    </component>\n  </settings>\n</unattend>\n");
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(check_user_name("  Broly ").unwrap(), "Broly");
        assert!(check_user_name("").is_err());
        assert!(check_user_name("Administrator").is_err());
        assert!(check_user_name("a/b").is_err());
        assert!(check_user_name("abcdefghijklmnopqrstu").is_err());
        assert!(check_user_name("dot.").is_err());
        assert!(check_user_name("José").is_ok());
    }

    #[test]
    fn xml() {
        let x = bypass_xml("amd64", "A&B");
        assert!(x.contains("<Name>A&amp;B</Name>"));
        assert!(x.contains("BypassTPMCheck") && x.contains("BypassSecureBootCheck") && x.contains("BypassRAMCheck"));
        assert!(x.contains("BypassNRO"));
        assert_eq!(x.matches("processorArchitecture=\"amd64\"").count(), 3);
    }
}
