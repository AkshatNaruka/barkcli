class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.92"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.92/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "00776bda82e9557d181f5238e57549564728e87f6cc059f2810ba6895ccf3245"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.92/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "187a8cc24ce20634d88edbdb61d03bae8f77eaf065106bd2a0d5176af8afd2b1"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.92/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0cc8a53f07301e85c26503461de99e812c146b8f87082208a6b40707d5b00b7c"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.92/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "77b57adf24c11285bdff1dc0db895ccee6e2804ca1f6f6ea2b4c9d6d1ba696ec"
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
