# 정리 대기 사항 (Ver. 1.0 완료 시점 메모)

사용자 승인(2026-12-10): "추후 버전 업 할 때는 문제가 없으면 삭제 진행"

다음 버전 업 빌드·검증이 문제없이 완료되면 아래 테스트 잔여물을 삭제할 것:

1. `C:\Users\BlueNEsea\AppData\Local\Temp\opencode\scrolltest\` — 스크롤 검증용 테스트 데이터 (src 80파일, tgt1/tgt2 폴더 60개)
2. `C:\Users\BlueNEsea\AppData\Roaming\PhotoSync\` — 디버깅 중 생성된 잔여 폴더 (안의 config.json은 앱이 읽지 않는 파일)

## 참고: 설정 파일 실제 위치
- 앱 설정은 `%APPDATA%\PhotoSync\config.json`이 아니라 **`%APPDATA%\config.json`** 에 저장/로드됨
  (`config.rs`의 `path.push("PhotoSync")` 뒤 `set_file_name("config.json")`이 서브폴더명을 덮어씀 — 의도된 동작인지 미확인, 임의 수정 금지)
- 사용자 실제 설정 백업본: `C:\Users\BlueNEsea\AppData\Local\Temp\opencode\config.user.backup.json`