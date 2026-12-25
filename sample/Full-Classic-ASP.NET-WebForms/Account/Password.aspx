<%@ Page Title="Change password" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Password.aspx.cs" Inherits="ClassASPNET.PasswordPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:ChangePassword ID="ctlChange" runat="server" ChangePasswordTitleText="Change your password" CancelDestinationPageUrl="~/Account/Status.aspx" ContinueDestinationPageUrl="~/Account/Status.aspx" OnChangingPassword="ctlChange_ChangingPassword" OnChangedPassword="ctlChange_ChangedPassword" OnChangePasswordError="ctlChange_ChangePasswordError" />
</div>
</asp:Content>
