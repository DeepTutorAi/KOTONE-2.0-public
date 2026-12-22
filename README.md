<div align="center">
  <img src="assets/kotone_app.png" alt="Kotone" width="128" height="128" />
  <h1 align="center" style="margin-top: 8px; margin-bottom: 4px;">KOTONE 2.0</h1>
  <p align="center">
    <strong>แปลเกมวิชวลโนเวลและ RPG ทั้งเกมเป็นภาษาไทย ด้วย AI ในเครื่องของคุณ หรือ AI บนคลาวด์ที่คุณเลือกเอง</strong>
  </p>
  <p align="center">
    <img src="https://img.shields.io/badge/Rust-Tauri_v2-FFD21E?logo=rust&logoColor=white" alt="Rust Tauri v2" />
    <img src="https://img.shields.io/badge/status-developing-2ea44f" alt="Status: Developing" />
    <img src="https://img.shields.io/badge/ภาษาไทย-รองรับ-FF6F00" alt="Thai supported" />
    <img src="https://img.shields.io/badge/version-0.1.5--dev-blue" alt="Version 0.1.5-dev" />
    <img src="https://img.shields.io/badge/license-MIT-lightgrey" alt="License" />
  </p>
</div>

---

**KOTONE 2.0** อ่านบทของเกมจากไฟล์ แปลทั้งเกมด้วย AI แล้วติดตั้งเป็นแพตช์ภาษาไทยลงในโฟลเดอร์เกม ถอดออกได้ทุกเมื่อโดยไฟล์ต้นฉบับกลับมาครบทุกไบต์

> ระบบแปลทับหน้าจอแบบเรียลไทม์ (Overlay และ OCR) ของรุ่นแรกถูกถอดออกแล้ว และไม่มีแผนนำกลับมา

## เกมที่แปลได้ตอนนี้

| ระบบเกม | อ่านบท | ติดตั้งคำแปล | หมายเหตุ |
|---|:---:|:---:|---|
| **RPG Maker MV / MZ** | ✅ | ✅ | แผนที่ เหตุการณ์ร่วม และบทพูดในฉากต่อสู้ |
| **TyranoScript** | ✅ | ✅ | ไฟล์ `.ks` ใน `data/scenario` รวมปุ่มตัวเลือก |
| Ren'Py | ✅ | ยังไม่ได้ | ยังไม่มีขั้นตอนใส่ฟอนต์ภาษาไทยให้เกม |
| RPG Maker XP / VX / Ace และเกมที่รวมหรือเข้ารหัสไฟล์ | ยังไม่ได้ | ยังไม่ได้ | Kotone บอกตั้งแต่ขั้นตรวจเกม ก่อนดาวน์โหลด AI |

แปลเฉพาะเกมที่เล่นแบบออฟไลน์ ถ้าพบระบบกันโกงหรือส่วนเล่นออนไลน์ Kotone จะไม่แตะไฟล์ของเกมนั้น

## ใช้งานอย่างไร

1. **เพิ่มเกม** เลือกโฟลเดอร์หรือไฟล์ `.exe` ของเกม Kotone จะตรวจให้ว่าแปลได้หรือไม่
2. **ตรวจตัวละคร** ใส่ชื่อภาษาไทยและเพศของตัวละคร เพื่อให้ชื่อและสรรพนามถูก ข้ามก่อนได้
3. **เลือก AI** ใช้ AI ในเครื่อง, Gemini หรือ Google Colab ถ้าใช้ในเครื่อง ดาวน์โหลดครั้งเดียว หยุดแล้วโหลดต่อได้
4. **แปล** ปิดหน้าต่างได้ งานแปลทำต่อที่ไอคอนข้างนาฬิกา หยุดแล้วแปลต่อจากเดิมได้
5. **ติดตั้งและเล่น** Kotone ตรวจไฟล์ทุกขั้น เก็บไฟล์ต้นฉบับไว้ในโฟลเดอร์ `.kotone` ของเกม

บรรทัดที่ AI แปลไม่ผ่านการตรวจจะแสดงเป็นภาษาเดิม และไม่ขวางการติดตั้ง เมื่อเกมอัปเดต Kotone แปลเฉพาะบรรทัดที่เปลี่ยน

## AI ที่ใช้แปล

เลือกได้ในหน้า AI และในขั้นตอนเพิ่มเกม เปลี่ยนกลางทางได้ บรรทัดที่แปลแล้วยังอยู่ครบ

| ทางเลือก | ต้องมี | บทเกมไปที่ไหน | เหมาะกับ |
|---|---|---|---|
| **เครื่องนี้** (ค่าเริ่มต้น) | การ์ดจอ 4 GB ขึ้นไปจะเร็ว | ไม่ออกจากเครื่อง | ใช้ฟรี ไม่จำกัดจำนวนบรรทัด |
| **Gemini ของ Google** | คีย์ Gemini ของคุณเอง | ส่งไปให้ Google | เครื่องไม่มีการ์ดจอ อยากได้สำนวนดี |
| **Google Colab** | บัญชี Google | อยู่ในไฟล์งานใน Google Drive ของคุณ | เครื่องไม่มีการ์ดจอ ไม่อยากใช้คีย์ |

- **Gemini** เริ่มที่ Gemini 4 Hydrogen เมื่อโควตาของวันหมดจึงไปต่อที่ 3.8 Flash, 3.7 Flash และ 3.5 Flash-Lite ตามลำดับ หนึ่งคำขอแปลได้สูงสุด 80 บรรทัด Kotone รอจังหวะโควตาต่อนาทีให้เอง
- **Google Colab** Kotone สร้างไฟล์ `.ipynb` หนึ่งไฟล์ คุณอัปโหลดไปที่ Colab แล้วกดเรียกใช้ทุกเซลล์ (Run all) เมื่อไฟล์คำแปลดาวน์โหลดลงเครื่อง Kotone ตรวจทุกบรรทัดแล้วนำเข้าให้เอง Kotone ไม่ต่อเข้าเครื่องของ Colab จากภายนอก เพราะกติกาของ Colab ไม่อนุญาต

### โมเดลในเครื่อง

| โมเดล | ขนาดดาวน์โหลด | เหมาะกับ |
|---|---|---|
| **Gemma 4 E4B** (ค่าเริ่มต้น) | 5.0 GB | คุณภาพภาษาไทยดีที่สุดที่วัดไว้ การ์ดจอ 4 GB ขึ้นไป |
| Gemma 4 E2B | 3.1 GB | เครื่องแรมน้อย หรือใช้ CPU อย่างเดียว |
| Qwen3.5 4B | 2.7 GB | ทางเลือกขนาดกลาง |
| Qwen3.5 2B | 1.3 GB | เครื่องสเปคต่ำ |

AI ทำงานบนการ์ดจอผ่าน Vulkan และเปลี่ยนไปใช้ CPU เองเมื่อการ์ดจอใช้ไม่ได้ Kotone เปิด AI เมื่อเริ่มแปล และปิดเองเมื่อแปลเสร็จหรือเมื่อเปิดเกม เพื่อคืนการ์ดจอให้เกม

## ความเป็นส่วนตัว

- เมื่อใช้ AI ในเครื่อง บทเกมและคำแปลไม่ออกจากเครื่อง AI รับคำขอเฉพาะจาก `127.0.0.1`
- เมื่อเลือก Gemini บทเกมถูกส่งไปให้ Google ถ้าเป็นคีย์ฟรี Google นำข้อความไปพัฒนาบริการได้ และอาจมีคนของ Google อ่าน Kotone ถามยืนยันก่อนส่งทุกครั้ง
- เมื่อเลือก Google Colab บทเกมอยู่ในไฟล์งานที่คุณอัปโหลดเอง
- คีย์ทุกตัวเก็บใน Windows Credential Manager คีย์ของผู้ให้บริการอื่นในหน้านักพัฒนาใช้ทดสอบแชตเท่านั้น
- ไม่มีการส่งข้อมูลการใช้งาน

ข้อจำกัดที่ทราบอยู่: [KNOWN_LIMITATIONS.md](docs/project_management/KNOWN_LIMITATIONS.md)

## สำหรับนักพัฒนา

ต้องมี Node.js, Rust (stable, MSVC) และ Visual Studio Build Tools

```bash
git clone https://github.com/DeepTutorAi/KOTONE-2.0-public.git
cd KOTONE-2.0-public
npm install
npm run tauri dev          # รันแบบนักพัฒนา
npm run tauri build        # สร้างตัวติดตั้ง
npm run test:ui            # เทสต์หน้าจอ
cargo test --manifest-path src-tauri/Cargo.toml
```

| ส่วน | ที่อยู่ |
|---|---|
| ตรวจเกมและอ่านบท | `src-tauri/src/game_analysis.rs`, `source_capability.rs`, `translation_project.rs` |
| งานแปลและการตรวจคำแปล | `src-tauri/src/translation_job.rs`, `translation_run.rs`, `token_validation.rs`, `translator/` |
| Gemini และ Google Colab | `src-tauri/src/translator/gemini.rs`, `src-tauri/src/colab/` |
| ติดตั้ง อัปเดต และถอดคำแปล | `src-tauri/src/translation_install.rs` |
| หน้าจอ | `src/control-center/`, ข้อความไทยและอังกฤษใน `src/i18n.js` |

สูตรการตั้งค่า AI ที่วัดผลไว้: [LOCAL_AI_RUNTIME_PLAYBOOK.md](docs/architecture/LOCAL_AI_RUNTIME_PLAYBOOK.md)

## License

**อนุญาตให้นำโค้ดของ KOTONE 2.0 ไปใช้ แก้ไข ดัดแปลง และแจกจ่ายต่อได้** ภายใต้ [MIT License](./LICENSE) โดยต้องคงข้อความลิขสิทธิ์และสัญญาอนุญาตเดิมไว้

ส่วนประกอบของผู้อื่นใช้สัญญาอนุญาตของตัวเอง ดูรายละเอียดที่ [licenses/](./licenses/)

- **KOTONE 2.0**: [MIT](./LICENSE)
- **ประกาศในตัวติดตั้ง**: [INSTALLER_LICENSE.txt](./licenses/INSTALLER_LICENSE.txt)
- **Gemma 4 Model**: [Apache 2.0](./licenses/gemma-4/LICENSE-APACHE-2.0.txt)
- **llama.cpp**: [MIT](./licenses/llama-cpp/LICENSE-MIT.txt)
