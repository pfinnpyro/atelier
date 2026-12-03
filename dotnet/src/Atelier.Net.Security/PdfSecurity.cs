namespace Atelier.Security;

/// <summary>The access level granted when opening a PDF.</summary>
public enum PdfPasswordAccess
{
    /// <summary>The PDF is unencrypted.</summary>
    Unencrypted,
    /// <summary>The PDF opened with its user password, which may be empty.</summary>
    User,
    /// <summary>The PDF opened with its owner password.</summary>
    Owner,
}

/// <summary>Actions allowed for user access in PDF viewers that honor these permissions.</summary>
[Flags]
public enum PdfPermissions
{
    /// <summary>No optional permissions are granted.</summary>
    None = 0,
    /// <summary>Print at standard quality.</summary>
    Print = 1 << 2,
    /// <summary>Modify content.</summary>
    Modify = 1 << 3,
    /// <summary>Copy content.</summary>
    Copy = 1 << 4,
    /// <summary>Add or edit annotations.</summary>
    Annotate = 1 << 5,
    /// <summary>Fill form fields.</summary>
    FillForms = 1 << 8,
    /// <summary>Assistive technology can extract content. Enabled for new exports.</summary>
    Accessibility = 1 << 9,
    /// <summary>Assemble and reorder pages.</summary>
    Assemble = 1 << 10,
    /// <summary>Print at high quality when printing is granted.</summary>
    HighQualityPrint = 1 << 11,
    /// <summary>All permissions are granted.</summary>
    All = Print | Modify | Copy | Annotate | FillForms | Accessibility | Assemble | HighQualityPrint,
}
