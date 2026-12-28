/* 播放视频附件：卡片详情的附件列表点开。外框和看文本附件的一样大（.tv），不随视频尺寸变；Esc 或点遮罩关闭 */
import { useEffect, useRef, useState } from 'react';
import { isImeKey } from '../../lib/util';
import { VIDEO_FAILED } from '../../lib/videoFile';
import { closeVideo, useUI } from '../../store/ui';
import { Tip } from '../bits';
import { Icon } from '../Icon';

export function VideoViewer() {
  const f = useUI(s => s.video);
  const [failed, setFailed] = useState<string | null>(null);
  const video = useRef<HTMLVideoElement>(null);
  const url = f?.url;

  useEffect(() => {
    if (!url) return;
    setFailed(null);
    video.current?.focus({ preventScroll: true });
    // 捕获阶段处理：Esc 只关播放器，不关下面的卡片详情。全屏时的 Esc 由浏览器用来退出全屏
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || isImeKey(e) || document.fullscreenElement) return;
      e.preventDefault();
      e.stopPropagation();
      closeVideo();
    };
    window.addEventListener('keydown', key, true);
    return () => window.removeEventListener('keydown', key, true);
  }, [url]);

  if (!f) return null;
  return (
    <div className="tv-wrap" role="dialog" aria-modal="true" aria-label={f.name} onClick={closeVideo}>
      <div className="tv" onClick={e => e.stopPropagation()}>
        <div className="tv-head">
          <Icon name="play" />
          <b className="tv-name" title={f.name}>
            {f.name}
          </b>
          <span className="spacer" />
          <a className="btn sm ghost" href={f.url} download={f.name}>
            <Icon name="download" />
            <span className="tv-bl">下载</span>
          </a>
          <Tip text="关闭  esc">
            <button type="button" className="icon-btn" aria-label="关闭" data-tip-align="end" onClick={closeVideo}>
              <Icon name="close" />
            </button>
          </Tip>
        </div>
        {failed === f.url ? (
          <div className="tv-empty" role="alert">
            <b>{VIDEO_FAILED}</b>
          </div>
        ) : (
          <div className="tv-video">
            <video key={f.url} ref={video} src={f.url} controls autoPlay playsInline onError={() => setFailed(f.url)} />
          </div>
        )}
      </div>
    </div>
  );
}
