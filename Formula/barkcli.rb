class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.80"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.80/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "778cd850c284f530e41473faa9a45adac5adf25812fff35f044efccfe6c42436"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.80/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "25776a431aea2a3af5bb1bfc2457648b9858b6ca8e3044a91613b842abdb87b1"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.80/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "53a6e8e826828bcd559e20c8b91ad2b0d8c6b69b7730ba3340beb465a5966c14"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.80/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "1304933c8384beca7bdee28d4fad7f582dc5e5624185eb0b41415f4ef58d0703"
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
