class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.78"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.78/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "1c4002115e51b53c5aea072f52b9b0a6cf7a1b18ca039e94d08238a596c6e930"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.78/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "6c48db58fc3136e55ba9297241f2026ac0ab5874a3b2e8d2440bf88115a13a5e"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.78/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "a06f9ea7d3062046cf2f92c23c1878ee447d3b361909bee9dc4bc109b05ce2b7"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.78/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "af291b2d7c87ee76b1fc0eb176dc0888e0b148872aaba7c93174c7f16f6a0723"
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
