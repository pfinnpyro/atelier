# Reproducing the standalone showcase

The generator uses the Atelier.Net publishing and format contracts. It has no pyro application references. Artwork is generated from scratch by assets.py. The checked-in JSON and XML documents are the exact serialized inputs.

The managed project uses Atelier.Net 0.4.3-publishing.d7f74e8. The native macOS arm64 engine is Atelier d7f74e843746f6033f7bf38a9611252c2f9fa0cd with the accompanying local zero-width diagonal patch (apply with git apply --unidiff-zero). Compile atelier-ffi in release mode, then use that native library when running the generator. The managed APIs and ABI are unchanged. For an unpatched control, run the same generator against the native package from the exact commit and retain verification/diagonal-zero.png and verification/diagonal-zero.pdf with an -unpatched suffix.

Pass the bundle directory as the only argument to the compiled generator. Python's Pillow, NumPy, pikepdf, and PyMuPDF are used by verify.py. Run build-index.py after verifying the PDFs and encrypted variants. Fonts used here are Arial and Georgia. The verification was run with the macOS system fonts and the bundled engine on arm64.

In the Atelier checkout, build the host native library with `dotnet/build-native.sh` (or the PowerShell equivalent on Windows). From the repository root, run `dotnet run --project dotnet/samples/PublishingShowcase/source/Showcase.csproj -- /absolute/path/to/output`. Prepare the output directory with the included `assets` folder and empty `docs`, `encrypted`, `previews`, `source`, and `verification` folders, or use a copy of the sample directory.
