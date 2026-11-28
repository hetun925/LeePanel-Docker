export interface ReleaseNote {
  version: string
  zh: string[]
  zhTW: string[]
  en: string[]
}

export const CHANGELOG_URL = 'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md'

export const RELEASE_NOTES: ReleaseNote[] = [
  {
    version: 'v1.0.26',
    zh: [
      '站点卡片的域名和目录地址不再显示下划线，改为悬停高亮，界面更简洁',
      '更新页版本说明只展示最近 2 个版本，完整历史通过“查看完整更新记录”打开',
      '修复“查看完整更新记录”链接在 Web 版中指向当前页地址的问题',
    ],
    zhTW: [
      '站點卡片的網域與目錄位址不再顯示底線，改為懸停高亮，介面更簡潔',
      '更新頁版本說明只顯示最近 2 個版本，完整歷史透過「檢視完整更新記錄」開啟',
      '修正「檢視完整更新記錄」連結在 Web 版中指向目前頁面位址的問題',
    ],
    en: [
      'Removed underlines from site domain and root path; they now highlight on hover for a cleaner card',
      'The Update page now shows only the two latest releases; older notes are available in the full changelog',
      'Fixed the full-changelog link pointing at the current page URL in the web edition',
    ],
  },
  {
    version: 'v1.0.25',
    zh: [
      '部署加固：只读根文件系统，仅 /data 持久化，/tmp 使用 noexec,nosuid,nodev tmpfs',
      '运行时镜像默认 TMPDIR=/tmp',
      '文档修正管理员口令的说明',
      '镜像只发布 v1.0.25 与 latest 版本标签',
    ],
    zhTW: [
      '部署加固：唯讀根檔案系統，僅 /data 持久化，/tmp 使用 noexec,nosuid,nodev tmpfs',
      '執行時映像預設 TMPDIR=/tmp',
      '文件修正管理員口令的說明',
      '映像只發布 v1.0.25 與 latest 版本標籤',
    ],
    en: [
      'Deployment hardening: read-only root, only /data persistent, /tmp on a noexec,nosuid,nodev tmpfs',
      'Runtime image defaults TMPDIR=/tmp',
      'Documentation correction for the admin password description',
      'Images publish only the v1.0.25 and latest tags',
    ],
  },
]
