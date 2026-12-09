class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.88"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.88/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "7b42d7c73caeeb450c567c49bc5325f0bb638abfc8491619d615e6ad627bfb74"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.88/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "0586caea4b3507858f4be157d7da656de91f957272e83ab35d88dd41e89c0e57"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.88/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3acda257ae74c02d096fe9383e40dbd941fd84dec870f4c30755f4880f04fd29"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.88/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "8119a82d46ee627c9555f827664c45cf8abeba33f590f9421f5cfe2380c923c7"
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
