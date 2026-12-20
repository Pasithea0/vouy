#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0601
#endif
#include <windows.h>
#include <aclapi.h>

int vouy_private_handle(HANDLE handle) {
    HANDLE token;
    DWORD size;
    union { TOKEN_USER user; BYTE bytes[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE]; } identity;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 0;
    BOOL ok = GetTokenInformation(token, TokenUser, &identity, sizeof(identity), &size);
    CloseHandle(token);
    if (!ok) return 0;

    PSECURITY_DESCRIPTOR sd = NULL;
    PSID owner = NULL;
    PACL acl = NULL;
    SECURITY_INFORMATION info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    if (GetSecurityInfo(handle, SE_FILE_OBJECT, info, &owner, NULL, &acl, NULL, &sd) != ERROR_SUCCESS) {
        HANDLE read = ReOpenFile(handle, READ_CONTROL, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                 FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        if (read == INVALID_HANDLE_VALUE) return 0;
        DWORD status = GetSecurityInfo(read, SE_FILE_OBJECT, info, &owner, NULL, &acl, NULL, &sd);
        CloseHandle(read);
        if (status != ERROR_SUCCESS) return 0;
    }
    PSID user = identity.user.User.Sid;
    ok = acl && owner && (EqualSid(owner, user) || IsWellKnownSid(owner, WinBuiltinAdministratorsSid));
    for (DWORD i = 0; ok && i < acl->AceCount; ++i) {
        ACCESS_ALLOWED_ACE *ace = NULL;
        if (!GetAce(acl, i, (void **)&ace)) { ok = FALSE; break; }
        if ((ace->Header.AceFlags & INHERIT_ONLY_ACE) || ace->Header.AceType == ACCESS_DENIED_ACE_TYPE) continue;
        if (ace->Header.AceType != ACCESS_ALLOWED_ACE_TYPE) { ok = FALSE; break; }
        PSID sid = &ace->SidStart;
        ok = EqualSid(sid, user) || IsWellKnownSid(sid, WinLocalSystemSid) || IsWellKnownSid(sid, WinBuiltinAdministratorsSid);
    }
    LocalFree(sd);
    return ok;
}

int vouy_set_private_acl(HANDLE handle) {
    HANDLE token = NULL;
    DWORD size = 0;
    union { TOKEN_USER user; BYTE bytes[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE]; } identity;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 0;
    BOOL ok = GetTokenInformation(token, TokenUser, &identity, sizeof(identity), &size);
    CloseHandle(token);
    if (!ok) return 0;

    BYTE system_sid_buf[SECURITY_MAX_SID_SIZE];
    DWORD system_sid_len = sizeof(system_sid_buf);
    if (!CreateWellKnownSid(WinLocalSystemSid, NULL, system_sid_buf, &system_sid_len)) return 0;

    BYTE admins_sid_buf[SECURITY_MAX_SID_SIZE];
    DWORD admins_sid_len = sizeof(admins_sid_buf);
    if (!CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, admins_sid_buf, &admins_sid_len)) return 0;

    EXPLICIT_ACCESSW ea[3];
    ZeroMemory(ea, sizeof(ea));
    PSID sids[3] = { identity.user.User.Sid, (PSID)system_sid_buf, (PSID)admins_sid_buf };
    for (int i = 0; i < 3; ++i) {
        ea[i].grfAccessPermissions = FILE_ALL_ACCESS;
        ea[i].grfAccessMode = SET_ACCESS;
        ea[i].grfInheritance = NO_INHERITANCE;
        ea[i].Trustee.TrusteeForm = TRUSTEE_IS_SID;
        ea[i].Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
        ea[i].Trustee.ptstrName = (LPWSTR)sids[i];
    }

    PACL dacl = NULL;
    if (SetEntriesInAclW(3, ea, NULL, &dacl) != ERROR_SUCCESS) return 0;

    SECURITY_INFORMATION info = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    DWORD status = SetSecurityInfo(handle, SE_FILE_OBJECT, info, NULL, NULL, dacl, NULL);
    if (status != ERROR_SUCCESS) {
        HANDLE reopened = ReOpenFile(handle, WRITE_DAC, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                     FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        if (reopened != INVALID_HANDLE_VALUE) {
            status = SetSecurityInfo(reopened, SE_FILE_OBJECT, info, NULL, NULL, dacl, NULL);
            CloseHandle(reopened);
        }
    }
    LocalFree(dacl);
    return status == ERROR_SUCCESS ? 1 : 0;
}
