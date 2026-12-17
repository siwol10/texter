//! OS와 무관한 공통 로직. 여기 있는 코드는 Windows·macOS가 함께 쓴다.
//!
//! - `keys`   : 키 분류 (셀 키 / 제외 키 / 자동 반복 판정)
//! - `rate`   : 타속 추정 (지수이동평균 + 무입력 감쇠)
//! - `anim`   : 애니메이션 상태 머신과 다음 프레임 시각 계산
//! - `image`  : 디코딩 → 합성 → 리사이즈 → 프리멀티플라이
//! - `config` : 설정 파일 읽기·쓰기
//! - `icon`   : 임시 앱 아이콘 그리기
//!
//! 2단계(공통 코어)와 3단계(이미지 로더)에서 채운다.

pub mod anim;
pub mod config;
pub mod icon;
pub mod image;
pub mod keys;
pub mod rate;
