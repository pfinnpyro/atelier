from pathlib import Path
from zipfile import ZipFile
from collections import Counter
from xml.etree import ElementTree as ET
import hashlib
import json
import numpy as np
from PIL import Image,ImageDraw
import pikepdf
import pymupdf

root=Path(__file__).resolve().parents[1]
manifest=json.loads((root/"manifest.json").read_text())
proof={"documents":[],"encrypted":[]}
for fixture in manifest["Documents"]:
    name=fixture["Slug"]
    path=root/"docs"/f"{name}.pdf"
    data=path.read_bytes()
    assert data.rstrip().endswith(b"%%EOF")
    with pikepdf.open(path,attempt_recovery=False) as pdf:
        warnings=pdf.check_pdf_syntax()
        assert not warnings, (name,warnings)
        assert pdf.Root.Pages.Count==len(pdf.pages)==fixture["Count"]
        form=pdf.Root.get("/AcroForm")
        fields=[{"name":str(f.T),"type":str(f.FT),"initial":str(f.get("/V",f.get("/AS","")))}
            for f in form.Fields] if form else []
        meta={k:str(v) for k,v in pdf.docinfo.items()}
        for key in ("Author","Creator","Producer","Subject","SubjectReference","Title","FileName","Revision","DocumentNumber","Keywords","Collection"):
            assert meta["/"+key].strip(), (name,key)
    with pymupdf.open(path) as pdf:
        assert not pdf.is_repaired
        sizes=Counter(f"{page.rect.width:.1f} × {page.rect.height:.1f}" for page in pdf)
        image_count=0
        links=0
        text=[]
        for page in pdf:
            item=page.get_pixmap(dpi=72,alpha=False)
            assert min(item.samples)<180
            image_count+=len(page.get_image_info())
            links+=len(page.get_links())
            text.append(page.get_text())
        (root/"verification"/f"{name}.txt").write_text("\n\f\n".join(text))
        if fixture["Type"]=="Brief template":
            assert "Record" in text[1] and "Record" in text[2]
            assert any("FIELD EDITIONS" in page and "REVIEW COPY" in page for page in text[1:4])
    with ZipFile(root/"docs"/f"{name}.docx") as zip:
        assert zip.testzip() is None
        w14="{http://schemas.microsoft.com/office/word/2010/wordml}"
        cc=list(ET.fromstring(zip.read("word/document.xml")).iter(w14+"checkbox"))
        assert len(cc)==sum(f["type"]=="/Btn" for f in fields)
        assert "docProps/custom.xml" in zip.namelist()
    proof["documents"].append({"id":name,"pages":fixture["Count"],"sha256":hashlib.sha256(data).hexdigest(),
        "page_sizes_pt":dict(sizes),"image_placements":image_count,"link_annotations":links,
        "form_fields":fields,"docx_checkbox_count":len(cc),"metadata":meta})
    if not fixture["Encrypted"]:
        continue
    locked=root/"encrypted"/f"{name}-encrypted.pdf"
    for password in ("","incorrect sample password"):
        try:
            pikepdf.open(locked,password=password,attempt_recovery=False).close()
        except pikepdf.PasswordError:
            pass
        else:
            raise AssertionError("Invalid password was accepted")
    with pikepdf.open(locked,password=manifest["OpenPassword"],attempt_recovery=False) as pdf:
        assert pdf.user_password_matched and len(pdf.pages)==fixture["Count"]
        assert pdf.encryption.R==6 and pdf.encryption.bits==256
        assert pdf.allow.modify_form and pdf.allow.print_lowres
        warnings=[w.replace(str(locked),locked.name) for w in pdf.check_pdf_syntax()]
        assert all("/ID" in w for w in warnings)
        fields_count=len(pdf.Root.AcroForm.Fields) if "/AcroForm" in pdf.Root else 0
        assert fields_count==len(fields)
    with pikepdf.open(locked,password=manifest["OwnerPassword"],attempt_recovery=False) as pdf:
        assert pdf.owner_password_matched
    proof["encrypted"].append({"id":name,"pages":fixture["Count"],"aes_bits":256,"wrong_and_missing_password_rejected":True,
        "owner_verified":True,"widgets_preserved":fields_count,"qpdf_warnings":warnings})

def raster(label):
    with Image.open(root/"verification"/f"diagonal-{label}.png") as png:
        return np.array(png.convert("RGB"))
omitted,zero,positive,old=(raster(which) for which in ("omitted","zero","positive","zero-unpatched"))
changed=lambda x,y: int(np.count_nonzero((x!=y).any(axis=2)))
assert changed(omitted,zero)==0
assert changed(zero,positive)>0
assert changed(old,zero)>0
proof["diagonal"]={"omitted_vs_zero_rgb_pixel_changes":0,
    "zero_vs_positive_rgb_pixel_changes":changed(zero,positive),
    "unpatched_zero_vs_fixed_zero_rgb_pixel_changes":changed(old,zero)}
(root/"verification"/"results.json").write_text(json.dumps(proof,indent=2))
covers=Image.new("RGB",(1200,1100),"#E8EEEB")
draw=ImageDraw.Draw(covers)
for i,path in enumerate(sorted((root/"previews").glob("*-p01.png"))):
    im=Image.open(path).convert("RGB")
    im.thumbnail((370,500))
    x=i%3*400+(400-im.width)//2;y=i//3*550+12
    covers.paste(im,(x,y))
    draw.text((x,y+im.height+9),path.stem.removesuffix("-p01"),fill="#17343c")
covers.save(root/"previews"/"gallery.jpg",quality=89)
print(json.dumps({"pages":sum(d["pages"] for d in proof["documents"]),"encrypted":len(proof["encrypted"]),"diagonal":proof["diagonal"]},indent=2))
