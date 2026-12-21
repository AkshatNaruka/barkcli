class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.95"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.95/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "7106805d25b18c3e38c5e06f470766ba7d0903cb8b1d2ac4f02226236d01c2e0"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.95/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "28cfee4a6180eb68fa1c6a7bd1aae89e4bb2b9de187c464e2f89cb9c3191fda4"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.95/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ddb0d688d5af0ecab0a0a4feb2b9259927ddd75466cb047c7fc2417fa6f9500f"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.95/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "f6eede573d9dc427e88a2e41e4347f050d148503f7b4169adacc93957003fdf9"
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
