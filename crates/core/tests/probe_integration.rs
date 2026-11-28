mod support;

use mini_sub_core::{probe_media, resolve_system_ffprobe, CoreError};
use support::media_fixture::MediaFixtureSet;

#[tokio::test]
async fn test_probe_media_rejects_unsupported_and_selects_track() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let single = probe_media(&ffprobe, &fx.single_audio_mp4).await.unwrap();
    assert!(!single.format_name.is_empty());
    assert_eq!(single.audio_tracks.len(), 1);
    assert!(
        single.duration_ms >= 1800 && single.duration_ms <= 2500,
        "unexpected single_audio_mp4 duration_ms: {}",
        single.duration_ms
    );
    assert_eq!((single.width, single.height), (640, 360));
    assert!(single.size_bytes > 0);
    assert!(single.video_codec.is_some());
    assert_eq!(single.audio_tracks[0].index, 0);
    assert_eq!(single.audio_tracks[0].language.as_deref(), Some("eng"));
    assert!(!single.audio_tracks[0].codec_name.is_empty());
    assert!(single.audio_tracks[0].sample_rate > 0);
    assert!(single.audio_tracks[0].channels > 0);

    let dual = probe_media(&ffprobe, &fx.dual_audio_mkv).await.unwrap();
    assert!(dual.format_name.contains("matroska"));
    assert_eq!(dual.audio_tracks.len(), 2);
    assert!(
        dual.duration_ms >= 1800 && dual.duration_ms <= 2500,
        "unexpected dual_audio_mkv duration_ms: {}",
        dual.duration_ms
    );
    assert_eq!((dual.width, dual.height), (640, 360));
    assert_eq!(dual.audio_tracks[0].index, 0);
    assert_eq!(dual.audio_tracks[1].index, 1);
    assert_ne!(
        dual.audio_tracks[0].stream_index,
        dual.audio_tracks[1].stream_index
    );
    assert_eq!(dual.audio_tracks[0].language.as_deref(), Some("eng"));
    assert_eq!(dual.audio_tracks[0].title.as_deref(), Some("English"));
    assert_eq!(dual.audio_tracks[1].language.as_deref(), Some("jpn"));
    assert_eq!(dual.audio_tracks[1].title.as_deref(), Some("Japanese"));

    assert!(matches!(
        probe_media(&ffprobe, &fx.no_audio_mp4).await,
        Err(CoreError::NoAudioTrack)
    ));
    assert!(matches!(
        probe_media(&ffprobe, &fx.proprietary_qsv).await,
        Err(CoreError::UnsupportedEncryptedMedia(_))
    ));
    assert!(matches!(
        probe_media(&ffprobe, &fx.corrupt_mp4).await,
        Err(CoreError::CorruptedMedia(_))
    ));
}
