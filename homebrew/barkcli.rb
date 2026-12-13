class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.93"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.93/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "1bee27234f9b70cf9f6f34d1b6ce6b4bacfa842530675444ae4421a12b38bdb6"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.93/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "d25a0e9f844411e03c33509843ae25022cb929ea1e6567845196ab1e05728c39"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.93/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "f63cfe5cd374fc5559bf9495b0911158e8f86d16c86f441d635a437038bb290f"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.93/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "27b7152f6bc28e6cebb2a1180a2f611d3e6a9a31135f296751a16a520da1e89c"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
