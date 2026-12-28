/* 视频附件：描述、评论里的链接画成播放器（lib/markdown），附件列表里点开播放（overlays/VideoViewer）。
   类型和服务端收的一样（board-core/src/files.rs 的 kind_of）；浏览器解不了的编码（部分 MOV）显示「放不了」，下载后看 */

const EXT = /\.(mp4|mov|webm)$/i;

/** 是不是能在界面里播放的视频；描述、评论里只有文件名，没有类型 */
export const isVideoFile = (name: string, mime?: string | null) => (mime ? mime.startsWith('video/') : EXT.test(name.trim()));

/** 播放器用的地址：带上起点，iOS 上没开始播时也画出第一帧，不是一块空白 */
export const videoSrc = (url: string) => `${url}#t=0.001`;

export const VIDEO_FAILED = '浏览器放不了这个视频，下载后再看';
